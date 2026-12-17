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
    network_time::{self, Anchor, Clock, Discipline, Model, Sample, Source},
    rtc, NS,
};

pub const DEFAULT_SERVER: [u8; 4] = include!(concat!(env!("OUT_DIR"), "/ntp_server.rs"));
static CLOCK: Mutex<CriticalSectionRawMutex, RefCell<Clock>> = Mutex::new(RefCell::new(Clock {
    ntp: None,
    rtc: None,
    rtc_verified: false,
}));

pub fn reset_ntp() {
    CLOCK.lock(|clock| {
        clock.borrow_mut().ntp = None;
        ACTIVE_SERVER.store(0, Ordering::Relaxed);
    });
}

pub fn time(now: u64) -> (Source, Option<i64>) {
    CLOCK.lock(|clock| clock.borrow().select(now))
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
            if calendar.is_none()
                || calendar
                    .zip(previous)
                    .is_some_and(|(current, (old, _))| current < old || current > old + 1)
            {
                clock.rtc = None;
                clock.rtc_verified = false;
            }
            if let Some(anchor) = rtc_anchor {
                clock.rtc = Some(anchor);
                if let Some(utc) = clock.ntp_at(anchor.mono_ns) {
                    clock.rtc_verified = utc.abs_diff(anchor.utc_ns) <= 150_000_000;
                }
            }
        });
        previous = calendar.map(|epoch| (epoch, before));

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
                    clock.rtc_verified = false;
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
