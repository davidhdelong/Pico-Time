//! NTP receiver on core 1 and DS3231 calendar tracking on core 0.
use core::{
    cell::RefCell,
    sync::atomic::{AtomicU32, Ordering},
};
use embassy_net::{
    udp::{PacketMetadata, UdpSocket},
    Ipv4Address, Stack,
};
use embassy_sync::blocking_mutex::{raw::CriticalSectionRawMutex, Mutex};
use embassy_time::{with_timeout, Duration, Instant, Timer};
use pico_time_core::{
    indicators::{Indicators, Mode},
    network_time::{self, Anchor, Clock, Discipline, Model, RtcSqw, Sample, Source},
    rtc, sqw_capture::Edge, NS,
};

pub const DEFAULT_SERVER: [u8; 4] = include!(concat!(env!("OUT_DIR"), "/ntp_server.rs"));
static CLOCK: Mutex<CriticalSectionRawMutex, RefCell<Clock>> = Mutex::new(RefCell::new(Clock {
    ntp: None,
    rtc: None,
    rtc_sqw: RtcSqw::new(),
    rtc_32k: RtcSqw::new(),
}));

pub fn reset_ntp() {
    CLOCK.lock(|clock| {
        let mut clock = clock.borrow_mut();
        clock.ntp = None;
        clock.rtc_sqw = RtcSqw::new();
        clock.rtc_32k = RtcSqw::new();
        ACTIVE_SERVER.store(0, Ordering::Relaxed);
    });
}

pub fn time(now: u64) -> (Source, Option<i64>) {
    CLOCK.lock(|clock| clock.borrow().select_input(now, crate::wwvb_settings::rtc_input()))
}

static FILTERED: AtomicU32 = AtomicU32::new(0);

static ACTIVE_SERVER: AtomicU32 = AtomicU32::new(0);

pub fn ntp_diagnostics() -> (Option<Model>, u32, core::net::Ipv4Addr) {
    CLOCK.lock(|clock| {
        (
            clock.borrow().ntp,
            FILTERED.load(Ordering::Relaxed),
            core::net::Ipv4Addr::from(ACTIVE_SERVER.load(Ordering::Relaxed).to_be_bytes()),
        )
    })
}

pub fn indicators(now: u64) -> Indicators {
    let (source, time) = time(now);
    let seconds = time.map(|t| t.div_euclid(NS));
    let blink = source == Source::Ntp && seconds.is_some_and(|s| s & 1 != 0);
    let rtc = matches!(source, Source::Holdover | Source::RtcOnly);
    Indicators {
        mode: if rtc { Mode::Rtc } else { Mode::Off },
        on: rtc || blink,
        colon_on: rtc || blink,
        utc_seconds: seconds,
        edge_ns: 0,
    }
}

#[embassy_executor::task]
pub async fn ntp_task(stack: Stack<'static>) {
    let mut rx_meta = [PacketMetadata::EMPTY; 2];
    let mut tx_meta = [PacketMetadata::EMPTY; 1];
    let mut rx = [0; 512];
    let mut tx = [0; 64];
    let mut socket = UdpSocket::new(stack, &mut rx_meta, &mut rx, &mut tx_meta, &mut tx);
    socket.bind(49152).unwrap();
    let mut buffer = [0; 512];
    let mut discipline = Discipline::default();
    let mut last_server = None;
    let mut configured = pico_time_core::wwvb_settings::Servers::new();
    loop {
        stack.wait_config_up().await;
        let servers = crate::wwvb_settings::settings().servers;
        if servers != configured {
            configured = servers.clone();
            discipline = Discipline::default();
            last_server = None;
            FILTERED.store(0, Ordering::Relaxed);
        }
        for &address in &servers {
            let server = (Ipv4Address::from(address.octets()), 123);
            let cookie = embassy_rp::clocks::RoscRng.next_u64().to_be_bytes();
            let sent = crate::now_ns();
            let result = with_timeout(Duration::from_secs(2), async {
                socket
                    .send_to(&network_time::request(cookie), server)
                    .await
                    .ok()?;
                loop {
                    let (size, remote) = socket.recv_from(&mut buffer).await.ok()?;
                    let now = crate::now_ns();
                    if remote.endpoint == server.into() {
                        if let Some((utc_ns, delay_ns)) =
                            network_time::reply(&buffer[..size], cookie, now - sent)
                        {
                            break Some(Sample {
                                anchor: Anchor {
                                    mono_ns: now,
                                    utc_ns,
                                },
                                delay_ns,
                            });
                        }
                    }
                }
            })
            .await;
            if crate::wwvb_settings::settings().servers != servers {
                break;
            }
            let Ok(Some(sample)) = result else { continue };
            if last_server != Some(address) {
                let model = CLOCK.lock(|clock| clock.borrow().ntp);
                discipline = Discipline::from_model(model);
                last_server = Some(address);
            }
            if let Some(model) = discipline.observe(sample) {
                CLOCK.lock(|clock| {
                    if crate::wwvb_settings::settings().servers == servers {
                        clock.borrow_mut().ntp = Some(model);
                        ACTIVE_SERVER
                            .store(u32::from_be_bytes(address.octets()), Ordering::Relaxed);
                    }
                });
            }
            FILTERED.store(discipline.rejected, Ordering::Relaxed);
            break;
        }
        for _ in 0..16 {
            if crate::wwvb_settings::settings().servers != servers {
                break;
            }
            Timer::after_secs(1).await;
        }
    }
}

static CLOCK32_PRESENT: Mutex<CriticalSectionRawMutex, RefCell<Option<u64>>> =
    Mutex::new(RefCell::new(None));

pub fn rtc_diagnostics(now: u64) -> (bool, Option<bool>, bool) {
    let sqw = SQW_PERIOD.lock(|last| last.borrow().is_some_and(|at| now.saturating_sub(at) < 1_500_000_000));
    let clock32 = crate::RTC_32K_ENABLE.then(|| {
        CLOCK32_PRESENT.lock(|last| last.borrow().is_some_and(|at| now.saturating_sub(at) < 1_500_000_000))
    });
    let qualified = CLOCK.lock(|clock| {
        let clock = clock.borrow();
        match crate::wwvb_settings::rtc_input() {
            pico_time_core::wwvb_settings::RtcInput::Sqw => clock.rtc_sqw.at(now).is_some(),
            pico_time_core::wwvb_settings::RtcInput::Clock32k => clock.rtc_32k.at(now).is_some(),
        }
    });
    (sqw, clock32, qualified)
}

#[embassy_executor::task]
pub async fn clock32_task(mut sm: embassy_rp::pio::StateMachine<'static, embassy_rp::peripherals::PIO1, 2>) {
    sm.tx().push(32767);
    sm.set_enable(true);
    let mut previous: Option<(u32, u64)> = None;
    loop {
        let mut empty_at = None;
        if let Some((_, received)) = previous {
            Timer::at(Instant::from_micros(received / 1000 + 990_000)).await;
            while crate::now_ns() < received + 1_020_000_000 {
                let before = crate::now_ns();
                if !sm.rx().empty() {
                    break;
                }
                empty_at = Some(before);
                Timer::after_micros(64).await;
            }
        }
        let mut sequence = !sm.rx().wait_pull().await;
        let received = crate::now_ns();
        let backlog = !sm.rx().empty() || sm.rx().stalled();
        while !sm.rx().empty() {
            sequence = !sm.rx().pull();
        }
        let regular = !backlog && previous.is_some_and(|(seq, at)| {
            sequence == seq.wrapping_add(1)
                && (995_000_000..=1_005_000_000).contains(&received.saturating_sub(at))
        });
        previous = Some((sequence, received));
        CLOCK32_PRESENT.lock(|last| *last.borrow_mut() = regular.then_some(received));
        let captured = empty_at.filter(|at| regular && received - at <= 1_000_000)
            .map(|at| at + (received - at) / 2);
        CLOCK.lock(|clock| {
            let mut clock = clock.borrow_mut();
            if let Some(at) = captured {
                let ntp = clock.ntp_at(received)
                    .and_then(|utc| utc.checked_sub((received - at) as i64));
                // The poll task may have published a rollover after this edge.
                let calendar = clock.rtc
                    .filter(|anchor| received.abs_diff(anchor.mono_ns) < 1_500_000_000)
                    .map(|anchor| anchor.utc_ns + (at as i64 - anchor.mono_ns as i64));
                clock.rtc_32k.observe_32k(at, ntp, calendar);
            } else {
                clock.rtc_32k = RtcSqw::new();
            }
        });
    }
}

static SQW_PERIOD: Mutex<CriticalSectionRawMutex, RefCell<Option<u64>>> =
    Mutex::new(RefCell::new(None));
static SQW_EDGE: Mutex<CriticalSectionRawMutex, RefCell<Option<Edge>>> =
    Mutex::new(RefCell::new(None));

#[embassy_executor::task]
pub async fn sqw_task(mut capture: crate::sqw_irq::Capture) {
    let mut rising: Option<u64> = None;
    loop {
        let (edge, _) = capture.next().await;
        if let Ok(edge) = edge {
            if edge.high {
                let regular = rising.is_some_and(|last| {
                    (995_000_000..=1_005_000_000).contains(&edge.at_ns.saturating_sub(last))
                });
                rising = Some(edge.at_ns);
                SQW_PERIOD.lock(|last| *last.borrow_mut() = regular.then_some(edge.at_ns));
            }
        } else {
            rising = None;
            SQW_PERIOD.lock(|last| *last.borrow_mut() = None);
        }
        let fault = edge.is_err();
        SQW_EDGE.lock(|latest| *latest.borrow_mut() = edge.ok());
        if fault {
            CLOCK.lock(|clock| clock.borrow_mut().rtc_sqw = RtcSqw::new());
        }
    }
}

#[embassy_executor::task]
pub async fn rtc_task(bus: &'static crate::SharedRtcBus) {
    let mut previous: Option<(i64, u64)> = None;
    let mut next_write = 0;
    loop {
        let mut bytes = [0; 16];
        let before = crate::now_ns();
        let read = crate::rtc_read(bus, 0, &mut bytes).await;
        let after = crate::now_ns();
        let calendar = if read && bytes[15] & 0x80 == 0 {
            rtc::decode(bytes[..7].try_into().unwrap())
                .filter(|t| (network_time::MIN_UTC..network_time::MAX_UTC).contains(t))
        } else {
            None
        };
        let rtc_anchor = calendar
            .zip(previous)
            .and_then(|(epoch, (old_epoch, old_before))| {
                let bracket = after.checked_sub(old_before)?;
                (epoch == old_epoch + 1 && bracket <= 100_000_000).then_some(Anchor {
                    mono_ns: old_before + bracket / 2,
                    utc_ns: epoch * NS,
                })
            });
        CLOCK.lock(|clock| {
            let mut clock = clock.borrow_mut();
            if read && bytes[14] & 0x9c != 0 {
                clock.rtc_sqw = RtcSqw::new();
            }
            if calendar.is_none()
                || calendar
                    .zip(previous)
                    .is_some_and(|(current, (old, _))| current < old || current > old + 1)
            {
                clock.rtc = None;
                clock.rtc_32k = RtcSqw::new();
                clock.rtc_sqw = RtcSqw::new();
            }
            if let Some(anchor) = rtc_anchor {
                clock.rtc = Some(anchor);
                let edge = SQW_EDGE.lock(|latest| *latest.borrow());
                if let Some(edge) = edge.filter(|edge| {
                    read && bytes[14] & 0x9c == 0
                        && edge.at_ns.abs_diff(anchor.mono_ns) <= 100_000_000
                }) {
                    let anchor = Anchor { mono_ns: edge.at_ns, ..anchor };
                    let utc = clock.ntp_at(after).and_then(|utc| {
                        utc.checked_sub(i64::try_from(after.checked_sub(edge.at_ns)?).ok()?)
                    });
                    clock.rtc_sqw.observe(anchor, utc);
                } else {
                    clock.rtc_sqw = RtcSqw::new();
                }
            }
        });
        previous = calendar.map(|epoch| (epoch, before));
        if read && crate::RTC_32K_ENABLE && bytes[15] & 0x88 == 0 {
            let _ = crate::rtc_write(bus, &[15, bytes[15] | 0x08]).await;
        }
        if read && bytes[14] & 0x9c != 0 {
            let _ = crate::rtc_write(bus, &[14, bytes[14] & !0x9c]).await;
        }

        let write_due = CLOCK.lock(|clock| {
            let clock = clock.borrow();
            let needs_sync = clock
                .rtc
                .zip(clock.ntp_at(after))
                .is_some_and(|(rtc, ntp)| {
                    rtc.at(after)
                        .is_some_and(|utc| utc.abs_diff(ntp) > 100_000_000)
                });
            (after >= next_write && (calendar.is_none() || needs_sync))
                .then(|| clock.ntp_at(after))
                .flatten()
        });
        if let Some(utc) = write_due {
            let epoch = utc.div_euclid(NS) + 1;
            let due = after + (epoch * NS - utc) as u64;
            Timer::at(Instant::from_micros(due.div_ceil(1_000))).await;
            let now = crate::now_ns();
            let aligned = CLOCK
                .lock(|clock| clock.borrow().ntp_at(now))
                .is_some_and(|utc| utc.abs_diff(epoch * NS) <= 25_000_000);
            if aligned && now.saturating_sub(due) < 25_000_000 {
                let write = rtc::encode(epoch).unwrap();
                CLOCK.lock(|clock| {
                    let mut clock = clock.borrow_mut();
                    clock.rtc = None;
                    clock.rtc_32k = RtcSqw::new();
                    clock.rtc_sqw = RtcSqw::new();
                });
                previous = None;
                next_write = now + 10 * NS as u64;
                let mut check = [0; 7];
                let mut status = [0];
                if crate::rtc_write(bus, &write).await
                    && crate::rtc_read(bus, 0, &mut check).await
                    && rtc::decode(&check) == Some(epoch)
                    && crate::rtc_read(bus, 15, &mut status).await
                    && crate::rtc_write(bus, &[15, status[0] & !0x80]).await
                    && crate::rtc_read(bus, 15, &mut status).await
                    && status[0] & 0x80 == 0
                {
                    next_write = now + 900 * NS as u64;
                }
            }
        }
        Timer::after_millis(25).await;
    }
}
