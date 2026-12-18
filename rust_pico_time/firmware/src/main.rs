#![no_std]
#![no_main]

mod bridge;
mod broadcast;
mod display;
mod gnss_config;
mod gps_uart;
#[cfg(not(feature = "wwvb-client"))]
mod http_request;
#[cfg(feature = "wwvb-client")]
mod wwvb_http;
mod mailbox;
mod network;
mod pps_dma;
mod pps_dma_config;
mod pps_dma_ring;
mod pps_program;
mod eeprom;
mod pps_trigger;
mod trigger_control;
mod sqw_irq;
#[cfg(feature = "l76k")]
mod rtc_profile;
mod status;
mod usb;
mod usb_descriptors;
#[cfg(feature = "wwvb")]
mod wwvb;
use status::State;

use core::{cell::RefCell, fmt::Write as _};
use embassy_executor::Spawner;
use embassy_rp::{
    bind_interrupts, dma,
    gpio::{Input, Level, Output, Pull},
    i2c,
    peripherals::{DMA_CH0, I2C0, I2C1, PIO0, PIO1, PIO2},
    pio::{self, program::pio_asm, Config as PioConfig, Pio, StateMachine},
    uart::Config as UartConfig,
};
use embassy_sync::blocking_mutex::{
    raw::{CriticalSectionRawMutex, ThreadModeRawMutex},
    Mutex,
};
use embassy_sync::signal::Signal;
use embassy_time::{with_timeout, Duration, Instant, Timer};
use embedded_hal_async::i2c::I2c as _;
use gps_uart::TimestampedUart;
use pico_time_core::{
    trim32k::{ResetReason, Trim32k},
    frequency_learning::Learner,
    clock::{pio_elapsed, pio_first, ReferencePolicy},
    edge_observer::RisingEdgeObserver,
    gnss::{self, Ubx},
    message_phase::MessagePhase,
    rtc, timezone_policy, timing, ubx,
};
use static_cell::StaticCell;

#[cfg(any(
    all(feature = "ubx", feature = "l76k"),
    all(feature = "wwvb-client", any(feature = "l76k", feature = "ubx")),
    not(any(feature = "ubx", feature = "l76k", feature = "wwvb-client"))
))]
compile_error!("Choose exactly one variant: l76k, ubx or wwvb-client");

#[cfg(feature = "wwvb-client")]
mod wwvb_client;
#[cfg(feature = "wwvb-client")]
mod wwvb_settings;

include!(concat!(env!("OUT_DIR"), "/wifi.rs"));
include!(concat!(env!("OUT_DIR"), "/presentation.rs"));
gps_uart_interrupt!();
const VARIANT: &str = if cfg!(feature = "wwvb-client") { "WWVB NTP client" } else if cfg!(feature = "ubx") { "UBX" } else { "L76K" };
fn now_ns() -> u64 {
    Instant::now().as_micros() * 1000
}

// All State access belongs to the one core-0 thread executor. No interrupt
// touches State: UART ingress has a separate short IRQ-safe queue. Masking
// interrupts across clock math/snapshot copies can overrun FIFO-disabled UART.
// Networking on core 1 receives owned snapshots and publishes counters back.
static SHARED: Mutex<ThreadModeRawMutex, RefCell<State>> = Mutex::new(RefCell::new(State::new()));
static LEARNER: Mutex<ThreadModeRawMutex, RefCell<Learner>> =
    Mutex::new(RefCell::new(Learner::new()));
static RTC_TRIM: Mutex<ThreadModeRawMutex, RefCell<Trim32k>> =
    Mutex::new(RefCell::new(Trim32k::new()));

const REFERENCE_POLICY: ReferencePolicy = ReferencePolicy {
    pps_timeout_ns: PPS_PRESENT_TIMEOUT_US * 1_000,
    gps_message_timeout_ns: GPS_HOLDOVER_TIMEOUT_MS * 1_000_000,
    sqw_timeout_ns: RTC_SQW_PRESENT_TIMEOUT_US * 1_000,
    recovery_good_pulses: GNSS_RECOVERY_GOOD_PULSES,
};

fn reset_trim(s: &mut State, reason: ResetReason) {
    RTC_TRIM.lock(|trim| {
        let mut trim = trim.borrow_mut();
        trim.reset(reason);
        s.trim32k = trim.status(now_ns(), s.rtc_aging, s.aging_config);
    });
}
fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    assert_eq!(
        embassy_rp::pac::SIO.cpuid().read(),
        0,
        "State is owned by core 0"
    );
    let result = SHARED.lock(|s| f(&mut s.borrow_mut()));
    PUBLISH_WAKE.signal(());
    result
}
fn state_snapshot() -> State {
    SHARED.lock(|s| *s.borrow())
}

static DISPLAY_WAKE: Signal<CriticalSectionRawMutex, ()> = Signal::new();
static LED_WAKE: Signal<CriticalSectionRawMutex, ()> = Signal::new();
static PUBLISH_WAKE: Signal<CriticalSectionRawMutex, ()> = Signal::new();
fn notify_indicators() {
    DISPLAY_WAKE.signal(());
    PUBLISH_WAKE.signal(());
}

#[embassy_executor::task]
async fn publish_snapshots(mut publisher: mailbox::Publisher<'static, State>) {
    loop {
        let _ = with_timeout(Duration::from_millis(50), PUBLISH_WAKE.wait()).await;
        let _ = bridge::publish_frame(&mut publisher, state_snapshot(), now_ns(), || {
            LED_WAKE.signal(())
        });
    }
}

#[embassy_executor::task]
async fn timing_heartbeat(mut reports: mailbox::Subscriber<'static, bridge::Counters>) {
    loop {
        let report = reports.try_read();
        let uart = gps_uart::statistics();
        state(|s| {
            if let Some(report) = report {
                report.apply(s);
            }
            s.uart = uart;
            let old = s.clock.rtc_phase.qualified;
            let now = now_ns();
            s.clock.tick(now);
            if !s.clock.gps_locked(now) {
                if !s.signal.present(now) {
                    reset_trim(s, ResetReason::SignalTimeout);
                } else {
                    RTC_TRIM.lock(|trim| {
                        let mut trim = trim.borrow_mut();
                        trim.pause_reference(now);
                        s.trim32k = trim.status(now, s.rtc_aging, s.aging_config);
                    });
                }
                LEARNER.lock(|learner| {
                    let mut learner = learner.borrow_mut();
                    learner.reset();
                    s.learning = learner.status();
                });
            } else if !s.signal.present(now) {
                reset_trim(s, ResetReason::SignalTimeout);
            }
            if old && !s.clock.rtc_phase.qualified {
                s.signal.reset();
            }
        });
        Timer::after_millis(250).await;
    }
}

bind_interrupts!(struct Irqs {
    PIO0_IRQ_0 => pio::InterruptHandler<PIO0>;
    PIO1_IRQ_0 => pio::InterruptHandler<PIO1>;
    PIO2_IRQ_0 => pio::InterruptHandler<PIO2>;
    DMA_IRQ_0 => dma::InterruptHandler<DMA_CH0>;
    I2C0_IRQ => i2c::InterruptHandler<I2C0>;
    I2C1_IRQ => i2c::InterruptHandler<I2C1>;
    USBCTRL_IRQ => embassy_rp::usb::InterruptHandler<embassy_rp::peripherals::USB>;
});

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    cortex_m::peripheral::SCB::sys_reset()
}

#[embassy_executor::task]
async fn physical_pps_task(mut pin: Input<'static>) {
    let mut observer = RisingEdgeObserver::default();
    loop {
        let before = now_ns();
        let high = pin.is_high();
        let observed = now_ns();
        if let Some(bracket) = observer.observe(before, observed, high) {
            state(|s| {
                s.clock
                    .pps_bracket_at(bracket.low_ns, bracket.high_ns, observed)
            });
            notify_indicators();
        }
        if high {
            pin.wait_for_low().await;
        } else {
            let _ = with_timeout(Duration::from_micros(50), pin.wait_for_high()).await;
        }
    }
}

fn capture_fault(reason: &'static str, backlog: bool) {
    state(|s| {
        s.capture_fault(reason, backlog);
        reset_trim(s, ResetReason::GpsReference);
    });
    notify_indicators();
}

#[embassy_executor::task]
async fn pps_task(
    mut sm: StateMachine<'static, PIO1, 0>,
    cfg: PioConfig<'static, PIO1>,
    mut irq: pio::Irq<'static, PIO1, { pico_time_core::capture_ring::PPS_IRQ_INDEX }>,
    mut dma: pps_dma::Capture,
) {
    loop {
        let Some(start) = dma.restart(&mut sm, &cfg).await else {
            capture_fault("START_BRACKET", false);
            Timer::after_millis(1).await;
            continue;
        };
        let mut previous = None;
        let mut timestamp = 0u64;
        let mut last_observed = 0;
        loop {
            let current = match dma.poll(&mut sm, now_ns()) {
                Ok(Some(word)) => word,
                Ok(None) => {
                    // IRQ wakes promptly after PUSH. DMA completion can lag
                    // the IRQ; a 1 ms service timeout also catches that order,
                    // DMA faults, and stalls without a second PPS interrupt.
                    let _ = with_timeout(Duration::from_millis(1), irq.wait()).await;
                    continue;
                }
                Err(fault) => {
                    capture_fault(fault.kind.name(), fault.backlog);
                    break;
                }
            };
            let observed = now_ns();
            state(|s| s.pps_dma_captures = s.pps_dma_captures.saturating_add(1));
            if last_observed != 0
                && observed.saturating_sub(last_observed) > REFERENCE_POLICY.pps_timeout_ns
            {
                capture_fault("CAPTURE_GAP", false);
                break;
            }
            let next = if let Some(prev) = previous {
                timestamp.checked_add(pio_elapsed(prev, current))
            } else {
                pio_first(current, start, observed).map(|v| v.0)
            };
            let Some(next) = next else {
                capture_fault("TIMEBASE", false);
                break;
            };
            timestamp = next;
            if timestamp > observed + 10_000 || observed.saturating_sub(timestamp) > 100_000_000 {
                capture_fault("TIMEBASE", false);
                break;
            }
            previous = Some(current);
            last_observed = observed;
            state(|s| {
                LEARNER.lock(|learner| {
                    let mut learner = learner.borrow_mut();
                    s.clock.pulse_with_learning(timestamp, observed, &mut learner);
                    s.learning = learner.status();
                });
            });
            // DMA carries the hardware capture; PIO notification wakes the
            // event-driven UTC phase consumers. GPIO proof remains independent.
            notify_indicators();
        }
    }
}

#[embassy_executor::task]
async fn signal_task(mut sm: StateMachine<'static, PIO1, 2>) {
    sm.tx().push(32767);
    sm.set_enable(true);
    let mut previous = 0u64;
    loop {
        // Poll only around the next expected report. Timestamp an empty FIFO
        // before reading a report so executor wake-up latency enters the bound.
        let mut empty_at = 0;
        if previous != 0 {
            Timer::at(Instant::from_micros(previous / 1000 + 990_000)).await;
            while now_ns() < previous + 1_020_000_000 {
                let before = now_ns();
                if !sm.rx().empty() {
                    break;
                }
                empty_at = before;
                Timer::after_micros(64).await;
            }
        }
        let mut seq = !sm.rx().wait_pull().await;
        let received = now_ns();
        let backlog = !sm.rx().empty() || sm.rx().stalled();
        while !sm.rx().empty() {
            seq = !sm.rx().pull();
        }
        previous = received;
        let capture = (empty_at != 0 && received - empty_at <= 1_000_000).then(|| {
            let half_width = (received - empty_at).div_ceil(2);
            (empty_at + half_width, half_width + 2_000)
        });
        if !rtc_uses_32k() {
            continue;
        }
        state(|s| {
            if !s.rtc_present || s.rtc_osf || s.rtc_conversion_pending || s.rtc_conversion_failed {
                reset_trim(s, ResetReason::RtcUnavailable);
                return;
            }
            let locked = s.clock.gps_locked(received) && !backlog;
            let captured = capture.map_or(received, |(stamp, _)| stamp);
            s.signal
                .report_period(seq, captured, locked, s.clock.pps_period_ns());
            #[cfg(feature = "l76k")]
            let usable = rtc_profile::current() == pico_time_core::wwvb_storage::RtcType::Crystal;
            #[cfg(not(feature = "l76k"))]
            let usable = true;
            s.clock.signal_32k_sample(
                captured, s.signal.pico_period_ns, usable && s.signal.qualified(received),
            );
            if backlog {
                reset_trim(s, ResetReason::CaptureGap);
                return;
            }
            RTC_TRIM.lock(|trim| {
                let mut trim = trim.borrow_mut();
                let reference = capture.and_then(|(midpoint, bound)| {
                    s.clock
                        .rtc_trim_reference(midpoint, received)
                        .map(|reference| (reference, bound))
                });
                trim.report(seq, captured, reference, s.aging_config);
                s.trim32k = trim.status(received, s.rtc_aging, s.aging_config);
            });
        });
    }
}

#[embassy_executor::task]
async fn sqw_task(mut capture: sqw_irq::Capture) {
    loop {
        let (edge, stats) = capture.next().await;
        state(|s| {
            s.rtc_sqw_observed_ns = stats.last_edge_ns;
            s.clock.rtc_observed(stats.last_edge_ns);
            s.rtc_sqw_capture = stats;
            if edge.is_err() {
                s.clock.rtc_capture_fault();
                return;
            }
            if let Some(edge) = edge.ok().filter(|_| {
                s.rtc_present && !s.rtc_osf && !s.rtc_conversion_pending && !s.rtc_conversion_failed
            }) {
                s.clock.rtc_edge_level(edge.at_ns, edge.high);
            } else {
                s.clock.invalidate_rtc();
            }
        });
        notify_indicators();
    }
}

async fn nmea_send(uart: &mut TimestampedUart, body: &str) -> bool {
    let mut text = heapless::String::<128>::new();
    let checksum = body.bytes().fold(0, |a, b| a ^ b);
    let _ = write!(text, "${body}*{checksum:02X}\r\n");
    uart.write_all(text.as_bytes()).await.is_ok() && uart.flush().await.is_ok()
}

async fn ubx_send(uart: &mut TimestampedUart, class: u8, id: u8, payload: &[u8]) -> bool {
    let mut frame = heapless::Vec::<u8, 48>::new();
    assert!(payload.len() <= frame.capacity() - 8);
    frame.extend_from_slice(&[0xb5, 0x62, class, id, payload.len() as u8, 0]).unwrap();
    frame.extend_from_slice(payload).unwrap();
    let (mut a, mut b) = (0u8, 0u8);
    for &byte in &frame[2..] {
        a = a.wrapping_add(byte);
        b = b.wrapping_add(a);
    }
    frame.extend_from_slice(&[a, b]).unwrap();
    uart.write_all(&frame).await.is_ok() && uart.flush().await.is_ok()
}

async fn ubx_enable(uart: &mut TimestampedUart) {
    // Match C's UART1 NAV-PVT, TIM-TP and NAV-SAT outputs. Retain the existing
    // generation-specific NAV-PVT VALSET fallback for newer receivers.
    for payload in [
        &[0x01, 0x07, 0, 1, 0, 0, 0, 0][..],
        &[0x0d, 0x01, 0, 1, 0, 0, 0, 0][..],
        &[0x01, 0x35, 0, 1, 0, 0, 0, 0][..],
        &[0, 1, 0, 0, 0x07, 0x00, 0x91, 0x20, 1][..],
    ] {
        let id = if payload.len() == 8 { 1 } else { 0x8a };
        ubx_send(uart, 6, id, payload).await;
        Timer::after_millis(100).await;
    }
}

#[embassy_executor::task]
async fn gnss_task(mut uart: TimestampedUart, bus: &'static SharedRtcBus) {
    use embassy_futures::select::{select, Either};
    Timer::after_millis(300).await;
    if GPS_CONFIGURE_MODULE && cfg!(feature = "l76k") {
        if let Some(command) = GPS_CHANGE_BAUD_COMMAND {
            nmea_send(&mut uart, command).await;
            Timer::after_millis(200).await;
            uart.set_baudrate(GPS_UART_BAUD);
        }
        nmea_send(&mut uart, "PCAS02,1000").await;
        nmea_send(&mut uart, "PCAS03,1,0,1,0,1,0,0,0,0,0,,,0,0").await;
    } else if GPS_CONFIGURE_MODULE {
        ubx_enable(&mut uart).await;
    }
    // Match C: module/baud setup completes before RX IRQ owns the stream.
    Timer::after_millis(50).await;
    uart.start_receive();
    if GPS_CONFIGURE_MODULE {
        gnss_config::restore(bus, &mut uart).await;
    }
    let mut valid_since = now_ns();
    let mut parser = Ubx::new();
    let mut line = heapless::Vec::<u8, 192>::new();
    let (mut start, mut last_byte) = (0, 0);
    loop {
        let byte = match select(gnss_config::REQUEST.wait(), uart.receive()).await {
            Either::First(mask) => {
                let (result, reconfigured) = gnss_config::store_and_apply(bus, &mut uart, mask).await;
                if reconfigured {
                    parser.reset();
                    line.clear();
                    valid_since = now_ns();
                    last_byte = 0;
                }
                gnss_config::RESPONSE.signal(result);
                continue;
            }
            Either::Second(Ok(byte)) if byte.at_ns >= valid_since => byte,
            Either::Second(Ok(_)) => continue,
            Either::Second(Err(())) => {
                parser.reset();
                line.clear();
                last_byte = 0;
                state(|s| s.clock.message_fault());
                notify_indicators();
                continue;
            }
        };
        let t = byte.at_ns;
        let c = byte.byte;
        if t.saturating_sub(last_byte) > 500_000_000 {
            parser.reset();
            line.clear();
        }
        last_byte = t;
        let fix = if cfg!(feature = "ubx") {
            // Each B5 following noise can begin a new header; refresh its age.
            if parser.header_pending() && c == 0xb5 {
                start = t;
            }
            let previous_errors = parser.checksum_errors();
            let event = parser.feed_event(c);
            if parser.checksum_errors() != previous_errors {
                state(|s| s.gps_checksum_errors = s.gps_checksum_errors.saturating_add(1));
            }
            match event {
                Some(ubx::Event::Pvt(pvt)) => {
                    state(|s| {
                        s.ubx_pvt = Some(pvt);
                        if pvt.has_position() {
                            s.navigation_position(
                                pvt.latitude_1e7,
                                pvt.longitude_1e7,
                                start,
                                now_ns(),
                            );
                        }
                    });
                    let fix = pvt.fix();
                    if fix.is_none() {
                        state(|s| s.clock.rejected += 1);
                    }
                    fix
                }
                Some(ubx::Event::Satellites(sat)) => {
                    state(|s| {
                        s.ubx_sat = sat;
                        s.ubx_sat_updated_ns = t;
                    });
                    None
                }
                Some(ubx::Event::TimePulse(tp)) => {
                    state(|s| {
                        s.ubx_tp = tp;
                        s.ubx_tp_updated_ns = t;
                    });
                    None
                }
                _ => None,
            }
        } else {
            if c == b'$' {
                line.clear();
                start = t;
            }
            if c == b'\n' {
                if line.first() == Some(&b'$') && !gnss::checksum_valid(&line) {
                    state(|s| s.gps_checksum_errors = s.gps_checksum_errors.saturating_add(1));
                }
                state(|s| {
                    s.navigation.apply(&line);
                });
                if let Some(gga) = gnss::gga(&line) {
                    state(|s| {
                        s.navigation.hdop = gga.hdop;
                        s.gga = Some(gga);
                        s.gga_updated_ns = t;
                        if gga.fix_quality > 0 && gga.position_valid {
                            s.navigation_position(gga.lat_e7, gga.lon_e7, start, now_ns());
                        }
                    });
                }
                let fix = match gnss::rmc_status(&line) {
                    Some(gnss::Rmc::Valid(fix)) => Some(fix),
                    Some(gnss::Rmc::Void) => {
                        state(|s| s.clock.rejected = s.clock.rejected.saturating_add(1));
                        None
                    }
                    None => None,
                };
                line.clear();
                fix
            } else {
                if line.push(c).is_err() {
                    line.clear();
                    state(|s| s.gps_line_drops = s.gps_line_drops.saturating_add(1));
                }
                None
            }
        };
        if let Some(f) = fix {
            state(|s| {
                let now = now_ns();
                // The C receiver offset corrects UTC labels for both protocols.
                s.clock.fix(f.epoch + GPS_NMEA_TIME_OFFSET_SEC, start, now);
                if f.position_valid {
                    s.navigation_position(f.lat_e7, f.lon_e7, start, now);
                }
            });
            notify_indicators();
        }
    }
}

type RtcBus = i2c::I2c<'static, RtcI2c, i2c::Async>;
type SharedRtcBus = embassy_sync::mutex::Mutex<ThreadModeRawMutex, RtcBus>;

#[embassy_executor::task]
async fn timezone_task() {
    let mut policy = timezone_policy::Policy::new(TIMEZONE_CONFIG);
    loop {
        let now = now_ns();
        let (position, utc) = state(|s| {
            (
                s.position,
                #[cfg(not(feature = "wwvb-client"))]
                s.clock.utc_ns(now).map(|t| t / pico_time_core::NS),
                #[cfg(feature = "wwvb-client")]
                wwvb_client::time(now).1.map(|t| t / pico_time_core::NS),
            )
        });
        // Geographic work stays outside State access and hardware timing tasks.
        let mut view = policy.update(position, now, utc);
        if cfg!(feature = "wwvb-client") {
            #[cfg(feature = "wwvb-client")]
            {
                let zone = wwvb_settings::zone();
                view = timezone_policy::Policy::new(timezone_policy::Config {
                    mode: timezone_policy::Mode::Manual(zone), ..TIMEZONE_CONFIG
                }).view();
            }
            #[cfg(not(feature = "wwvb-client"))]
            let _ = &mut view;
        }
        state(|s| s.timezone = view);
        Timer::after_secs(1).await;
    }
}
const RTC_DEADLINE: Duration = Duration::from_millis(20);
async fn rtc_read(bus: &SharedRtcBus, register: u8, bytes: &mut [u8]) -> bool {
    let mut bus = bus.lock().await;
    matches!(
        with_timeout(RTC_DEADLINE, bus.write_read(0x68u8, &[register], bytes)).await,
        Ok(Ok(()))
    )
}
async fn rtc_write(bus: &SharedRtcBus, bytes: &[u8]) -> bool {
    let mut bus = bus.lock().await;
    rtc_write_locked(&mut bus, bytes).await
}
async fn rtc_write_locked(bus: &mut RtcBus, bytes: &[u8]) -> bool {
    matches!(
        with_timeout(RTC_DEADLINE, bus.write(0x68u8, bytes)).await,
        Ok(Ok(()))
    )
}

fn calendar_write_epoch(request: rtc::CalendarWrite) -> Option<i64> {
    SHARED.lock(|s| s.borrow().clock.rtc_calendar_write_epoch(request, now_ns()))
}

async fn rtc_write_calendar(
    bus: &SharedRtcBus,
    request: rtc::CalendarWrite,
    due: u64,
) -> Option<(i64, bool)> {
    if due != 0 {
        Timer::at(Instant::from_micros(due.div_ceil(1000))).await;
        while calendar_write_epoch(request).is_none() {
            if now_ns() >= due + rtc::PPS_CALENDAR_WRITE_WINDOW_NS {
                return None;
            }
            Timer::after_micros(500).await;
        }
    }
    let (utc, written) = {
        let mut bus = bus.lock().await;
        let utc = calendar_write_epoch(request)?;
        let write = rtc::encode(utc)?;
        state(|s| {
            s.clock.invalidate_rtc();
            s.signal.reset();
        });
        (utc, rtc_write_locked(&mut bus, &write).await)
    };
    let mut readback = [0; 7];
    let mut status = [0];
    let verified = written
        && rtc_read(bus, 0, &mut readback).await
        && rtc::decode(&readback).is_some_and(|actual| (utc..=utc + 1).contains(&actual))
        && rtc_read(bus, 15, &mut status).await
        && rtc_write(bus, &[15, timing::status_output_bits(status[0], rtc_uses_32k()) & !0x80]).await
        && rtc_read(bus, 15, &mut status).await
        && status[0] & 0x80 == 0;
    Some((utc, verified))
}

fn rtc_uses_32k() -> bool {
    #[cfg(feature = "l76k")]
    if rtc_profile::current() == pico_time_core::wwvb_storage::RtcType::Mems {
        return false;
    }
    RTC_32K_ENABLE
}

fn rtc_aging_target(s: &State, now: u64) -> Option<i8> {
    if s.rtc_conversion_pending || s.rtc_conversion_failed {
        return None;
    }
    if !rtc_uses_32k() {
        return s.clock.aging_target_with_config(now, s.rtc_aging, s.aging_config);
    }
    if !s.clock.gps_locked(now) || !s.clock.rtc_qualified(now)
        || !s.signal.qualified(now) || s.rtc_osf
    {
        return None;
    }
    RTC_TRIM.lock(|trim| trim.borrow().status(now, s.rtc_aging, s.aging_config).candidate)
}

async fn rtc_begin_trim(bus: &SharedRtcBus, target: i8, current: i8) -> Option<bool> {
    let mut bus = bus.lock().await;
    let mut register = [0];
    if !matches!(with_timeout(RTC_DEADLINE, bus.write_read(0x68u8, &[16], &mut register)).await, Ok(Ok(())))
        || register[0] as i8 != current
    {
        return None;
    }
    state(|s| {
        let now = now_ns();
        if s.rtc_aging != current || rtc_aging_target(s, now) != Some(target) {
            return None;
        }
        // A timed-out write may have reached the chip. Invalidate before issuing it.
        s.clock.aging_applied(now);
        s.rtc_drift = pico_time_core::calendar_drift::CalendarDrift::new();
        s.signal.reset();
        reset_trim(s, ResetReason::TrimChanged);
        s.rtc_conversion_pending = true;
        Some(())
    })?;
    Some(rtc_write_locked(&mut bus, &[16, target as u8]).await)
}
async fn rtc_apply_conversion(bus: &SharedRtcBus, target: i8) -> bool {
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut started = false;
    while Instant::now() < deadline {
        let mut status = [0; 3];
        if !rtc_read(bus, 14, &mut status).await
            || status[0] & 0x80 != 0 || status[1] & 0x80 != 0 || status[2] as i8 != target
        {
            return false;
        }
        if status[0] & 0x20 == 0 && status[1] & 4 == 0 {
            if started {
                return true;
            }
            let mut control = [0];
            if !rtc_write(bus, &[14, status[0] | 0x20]).await
                || !rtc_read(bus, 14, &mut control).await || control[0] & 0x20 == 0
            {
                return false;
            }
            started = true;
        }
        Timer::after_millis(10).await;
    }
    false
}

#[embassy_executor::task]
async fn rtc_task(bus: &'static SharedRtcBus) {
    #[cfg(feature = "l76k")]
    rtc_profile::restore(bus).await;
    let mut data = [0; 19];
    let mut next_calendar_check = 0;
    loop {
        let ok = rtc_read(bus, 0, &mut data).await;
        let t = now_ns();
        let calendar = if ok && data[15] & 0x80 == 0 {
            rtc::decode(data[..7].try_into().unwrap())
        } else {
            None
        };
        state(|s| {
            s.rtc_present = ok;
            s.rtc_osf = !ok || data[15] & 0x80 != 0;
            s.clock.rtc_calendar_sample(calendar, t);
            if calendar.is_none() {
                reset_trim(s, ResetReason::RtcUnavailable);
            }
            if let Some((rtc, gps)) = calendar.zip(s.clock.fresh_gps_calendar(t)) {
                s.rtc_drift.observe(gps, rtc, t);
            }
            if calendar
                .zip(s.clock.fresh_gps_calendar(t))
                .is_some_and(|(rtc, gps)| rtc.abs_diff(gps) < RTC_SYNC_FORCE_SET_SEC)
            {
                s.rtc_sync_ns = Some(t);
            }
            if ok {
                if !s.rtc_osf_boot_read {
                    s.rtc_osf_boot_read = true;
                    s.rtc_osf_at_boot = data[15] & 0x80 != 0;
                }
                if s.rtc_aging != data[16] as i8 {
                    reset_trim(s, ResetReason::TrimChanged);
                }
                s.rtc_aging = data[16] as i8;
                s.rtc_temperature = data[17] as i8 as f32 + (data[18] >> 6) as f32 * 0.25;
            }
        });
        notify_indicators();
        if ok {
            let control = data[14] & !0x9c;
            if data[14] != control {
                let _ = rtc_write(bus, &[14, control]).await;
            }
            if (data[15] & 8 != 0) != rtc_uses_32k() {
                let status = timing::status_output_bits(data[15], rtc_uses_32k());
                let _ = rtc_write(bus, &[15, status]).await;
            }
            let set = state(|s| {
                if s.clock.gps_locked(t) {
                    let utc = s.clock.pps_epoch()?;
                    if calendar.is_some() && t < next_calendar_check {
                        return None;
                    }
                    let discrepancy = calendar.map(|old| old.abs_diff(utc));
                    if discrepancy.is_none_or(|delta| delta >= RTC_SYNC_FORCE_SET_SEC) {
                        Some((
                            rtc::CalendarWrite::Pps { after_ns: s.clock.last_pps, epoch: utc + 1 },
                            s.clock.last_pps + s.clock.pps_period_ns() as u64,
                        ))
                    } else {
                        let delay = if discrepancy.is_some_and(|delta| delta <= 1) {
                            RTC_SYNC_EXTENDED_MS
                        } else {
                            RTC_SYNC_INTERVAL_MS
                        };
                        next_calendar_check = t.saturating_add(delay * 1_000_000);
                        None
                    }
                } else if calendar.is_none() {
                    s.clock.fresh_gps_calendar(t).map(|epoch| (rtc::CalendarWrite::Coarse { epoch }, 0))
                } else {
                    None
                }
            });
            if let Some((request, due)) = set {
                if let Some((utc, verified)) = rtc_write_calendar(bus, request, due).await {
                    state(|s| {
                        s.rtc_osf = !verified;
                        if verified {
                            s.rtc_calendar_writes += 1;
                            s.rtc_drift = pico_time_core::calendar_drift::CalendarDrift::new();
                            s.rtc_sync_ns = Some(now_ns());
                            next_calendar_check = now_ns().saturating_add(RTC_SYNC_INTERVAL_MS * 1_000_000);
                            s.clock.rtc_calendar_sample(Some(utc), now_ns());
                        }
                    });
                }
            }
            let trim = state(|s| rtc_aging_target(s, now_ns()).map(|target| (target, s.rtc_aging)));
            if let Some((target, current)) = trim {
                if let Some(written) = rtc_begin_trim(bus, target, current).await {
                    let mut verify = [0];
                    let matched = written
                        && rtc_read(bus, 16, &mut verify).await && verify[0] as i8 == target;
                    let applied = matched && rtc_apply_conversion(bus, target).await;
                    state(|s| {
                        s.rtc_conversion_pending = false;
                        s.rtc_conversion_failed = !applied;
                        if matched {
                            s.rtc_aging = target;
                        }
                        if applied {
                            s.rtc_aging_adjustments += 1;
                        }
                        s.clock.invalidate_rtc();
                        s.signal.reset();
                        reset_trim(s, ResetReason::TrimChanged);
                    });
                }
            }
        }
        #[cfg(feature = "l76k")]
        rtc_profile::service(bus).await;
        #[cfg(not(feature = "l76k"))]
        Timer::after_secs(1).await;
    }
}

#[embassy_executor::task]
async fn watchdog_task(mut dog: embassy_rp::watchdog::Watchdog) {
    let timeout = Duration::from_millis(WATCHDOG_TIMEOUT_MS);
    dog.start(timeout);
    let started = now_ns();
    loop {
        Timer::after_millis((WATCHDOG_TIMEOUT_MS / 4).min(1000)).await;
        let t = now_ns();
        let healthy = state(|s| bridge::network_heartbeat_fresh(t, started, s.last_network_poll));
        if healthy {
            dog.feed(timeout);
        }
    }
}

#[embassy_executor::main(
    executor = "embassy_rp::executor::Executor",
    entry = "cortex_m_rt::entry"
)]
async fn main(spawner: Spawner) {
    embassy_rp::install_core0_stack_guard().expect("core 0 stack guard");
    let p = embassy_rp::init(Default::default());
    spawner.spawn(usb::task(p.USB).unwrap());
    state(|s| {
        s.clock.physical_bounds_required = true;
        s.clock.regression_monitor = true;
        s.clock.reference_policy = REFERENCE_POLICY;
        s.pps_trigger_gpio = PPS_TRIGGER_GPIO;
        s.signal.rate.enabled = RTC_32K_ENABLE;
        s.timezone = timezone_policy::Policy::new(TIMEZONE_CONFIG).view();
        s.display_local = DISPLAY_LOCAL;
        s.display_enabled = TM1637_ENABLE;
        s.http_enabled = HTTP_SERVER_ENABLE;
        s.http_port = HTTP_SERVER_PORT;
        s.ntp_request_limit = SNTP_MAX_REQUESTS_PER_SECOND;
        s.aging_config = AGING_CONFIG;
        s.clock.rtc_frequency_interval_ns = AGING_CONFIG.sample_interval_ns();
        s.wifi_auth = WIFI_AUTH_NAME;
        s.clock.servo.set_gains(PPS_AB_ALPHA_SHIFT, PPS_AB_BETA_SHIFT);
        s.clock.servo.set_interval_filter(PPS_MEDIAN_WINDOW, PPS_OUTLIER_FLOOR_NS);
        s.clock.message_phase = MessagePhase::with_config(MESSAGE_PHASE_CONFIG);
        s.clock.holdover_policy = timing::HoldoverPolicy {
            max_seconds: RTC_HOLDOVER_MAX_DURATION_S,
            max_error_ns: RTC_HOLDOVER_MAX_ERROR_NS,
            margin_ns: RTC_HOLDOVER_MARGIN_NS,
        };
        s.display_brightness = TM1637_BRIGHTNESS;
        s.wifi_rssi_enabled = WIFI_RSSI_ENABLE;
        s.usb_debug_log = DEBUG_LOG;
    });
    let dog = embassy_rp::watchdog::Watchdog::new(p.WATCHDOG);
    spawner.spawn(watchdog_task(dog).unwrap());
    let (controller, scl, sda) = rtc_i2c_pins!(p);
    let mut i2c_config = i2c::Config::default();
    i2c_config.frequency = RTC_I2C_BAUD;
    let bus = i2c::I2c::new_async(controller, scl, sda, Irqs, i2c_config);
    static RTC_BUS: StaticCell<SharedRtcBus> = StaticCell::new();
    let bus: &'static SharedRtcBus = RTC_BUS.init(SharedRtcBus::new(bus));
    let (pps_pin, sqw_pin, clock32_pin) = signal_pins!(p);
    let mut timing = Pio::new(p.PIO1, Irqs);
    if let Some(clock32_pin) = clock32_pin {
        let prog32 = pio_asm!(
            "pull block",
            "mov x, ~null",
            ".wrap_target",
            "mov y, osr",
            "count:",
            "wait 0 pin 0",
            "wait 1 pin 0",
            "jmp y--, count",
            "mov isr, x",
            "push noblock",
            "nop",
            "jmp x--, done",
            "done:",
            "nop",
            ".wrap"
        );
        let loaded32 = timing.common.load_program(&prog32.program);
        let mut pin32 = timing.common.make_pio_pin(clock32_pin);
        pin32.set_pull(Pull::Up);
        let mut cfg32 = PioConfig::default();
        cfg32.use_program(&loaded32, &[]);
        cfg32.set_in_pins(&[&pin32]);
        timing.sm2.set_config(&cfg32);
        if cfg!(feature = "wwvb-client") {
            #[cfg(feature = "wwvb-client")]
            spawner.spawn(wwvb_client::clock32_task(timing.sm2).unwrap());
        } else {
            spawner.spawn(signal_task(timing.sm2).unwrap());
        }
    }
    if !cfg!(feature = "wwvb-client") {
        let prog = pps_program::program();
        let loaded = timing.common.load_program(&prog);
        // SAFETY: both owners are strictly input-only. Input supplies pad sampling
        // and the GPIO level IRQ; PIO supplies JMP-PIN capture. Configure Input
        // first, then PIO's mux once. Neither task reconfigures direction/mux and
        // both live forever, so there are no competing writes or driver drops.
        let physical_pps = Input::new(unsafe { pps_pin.clone_unchecked() }, Pull::Down);
        let mut pin = timing.common.make_pio_pin(pps_pin);
        pin.set_pull(Pull::Down);
        // PIO2 reads the same pad without changing its PIO1 capture mux.
        // Leave the output low until the EEPROM setting has been restored.
        let pps_trigger = if let Some(pin) = trigger_pin!(p) {
            let mut trigger = Pio::new(p.PIO2, Irqs);
            let output = trigger.common.make_pio_pin(pin);
            let program = trigger.common.load_program(&pps_trigger::program(GPS_PPS_GPIO));
            let mut config = PioConfig::default();
            config.use_program(&program, &[]);
            config.set_set_pins(&[&output]);
            trigger.sm0.set_config(&config);
            trigger.sm0.set_pins(Level::Low, &[&output]);
            trigger.sm0.set_pin_dirs(pio::Direction::Out, &[&output]);
            Some((trigger, output, config))
        } else {
            None
        };
        let mut cfg = PioConfig::default();
        cfg.use_program(&loaded, &[]);
        cfg.set_jmp_pin(&pin);
        // RP2350 default 150 MHz / 1.5 = 100 MHz, 50 MHz decrement counter.
        assert_eq!(embassy_rp::clocks::clk_sys_freq(), 150_000_000);
        cfg.clock_divider = cyw43_pio::DEFAULT_CLOCK_DIVIDER / 4 * 3;
        timing.sm0.set_config(&cfg);
        spawner.spawn(physical_pps_task(physical_pps).unwrap());
        static PPS_RING: StaticCell<pps_dma::Ring> = StaticCell::new();
        let capture = pps_dma::Capture::new(p.DMA_CH1, PPS_RING.init(pps_dma::Ring::new()));
        spawner.spawn(pps_task(timing.sm0, cfg, timing.irq1, capture).unwrap());
        spawner.spawn(sqw_task(sqw_irq::Capture::new(sqw_pin)).unwrap());
        let mut uc = UartConfig::default();
        uc.baudrate = GPS_START_BAUD;
        let (uart, tx, rx) = gps_uart_pins!(p);
        let uart = TimestampedUart::new(uart, tx, rx, GpsIrqs, uc).await;
        spawner.spawn(rtc_task(bus).unwrap());
        spawner.spawn(gnss_task(uart, bus).unwrap());
        if let Some((pio, output, config)) = pps_trigger {
            spawner.spawn(trigger_control::task(pio, output, config, bus).unwrap());
        }
    } else {
        #[cfg(feature = "wwvb-client")]
        {
            wwvb_settings::restore(bus).await;
            spawner.spawn(wwvb_settings::task(bus).unwrap());
            spawner.spawn(wwvb_client::sqw_task(sqw_irq::Capture::new(sqw_pin)).unwrap());
            spawner.spawn(wwvb_client::rtc_task(bus).unwrap());
        }
    }
    spawner.spawn(timezone_task().unwrap());
    #[cfg(feature = "wwvb")]
    {
        use embassy_rp::pwm::Pwm;

        let (slice, a, b) = wwvb_pins!(p);
        let pwm = Pwm::new_output_ab(slice, a, b, wwvb::pwm_config());
        spawner.spawn(wwvb::task(pwm).unwrap());
        spawner.spawn(wwvb::storage_task(bus).unwrap());
    }
    if let Some((clk, dio)) = display_pins!(p) {
        spawner.spawn(
            display::task(Output::new(clk, Level::High), embassy_rp::gpio::Flex::new(dio))
                .unwrap(),
        );
    }

    // The timing owner never shares a mutable State with networking. Mailbox
    // copies run with interrupts enabled; only publication tags are atomic.
    static FRAMES: StaticCell<mailbox::Mailbox<State>> = StaticCell::new();
    static REPORTS: StaticCell<mailbox::Mailbox<bridge::Counters>> = StaticCell::new();
    let (mut frame_tx, frame_rx) = FRAMES.init(mailbox::Mailbox::new()).split();
    let (report_tx, report_rx) = REPORTS.init(mailbox::Mailbox::new()).split();
    assert!(bridge::publish_frame(
        &mut frame_tx,
        state_snapshot(),
        now_ns(),
        || LED_WAKE.signal(())
    ));
    spawner.spawn(publish_snapshots(frame_tx).unwrap());
    spawner.spawn(timing_heartbeat(report_rx).unwrap());
    use embassy_rp::interrupt::InterruptExt;
    embassy_rp::interrupt::DMA_IRQ_0.disable();
    static CORE1_STACK: StaticCell<embassy_rp::multicore::Stack<32768>> = StaticCell::new();
    let hw = network::Hardware {
        pio: p.PIO0,
        dma: p.DMA_CH0,
        power: p.PIN_23,
        cs: p.PIN_25,
        data: p.PIN_24,
        clock: p.PIN_29,
    };
    embassy_rp::multicore::spawn_core1(
        p.CORE1,
        CORE1_STACK.init(embassy_rp::multicore::Stack::new()),
        move || network::start(hw, frame_rx, report_tx),
    );
    core::future::pending::<()>().await;
}
