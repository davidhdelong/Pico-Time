//! Core-0 ownership of the PWM slice and envelope. Core 1 only changes settings.
use core::fmt::Write;
use core::sync::atomic::{AtomicU32, AtomicU8, Ordering::Relaxed};
use embassy_futures::select::select;
use embassy_rp::pwm::{Config, Pwm};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use embassy_time::Timer;
use pico_time_core::{
    timing::Quality,
    wwvb::{Envelope, Schedule},
    NS,
};

static CONFIG: AtomicU32 = AtomicU32::new(0);
static STATUS: AtomicU8 = AtomicU8::new(0);
static CHANGED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

pub fn configure(schedule: Schedule) {
    CONFIG.store(
        u32::from(schedule.start)
            | (u32::from(schedule.stop) << 11)
            | (u32::from(schedule.enabled) << 22),
        Relaxed,
    );
    CHANGED.signal(());
}

fn schedule() -> Schedule {
    let packed = CONFIG.load(Relaxed);
    Schedule {
        start: (packed & 0x7ff) as u16,
        stop: ((packed >> 11) & 0x7ff) as u16,
        enabled: packed & (1 << 22) != 0,
    }
}

pub fn append_health(out: &mut impl Write) -> core::fmt::Result {
    let settings = schedule();
    write!(
        out,
        ",\"wwvb_enabled\":{},\"wwvb_start\":{},\"wwvb_stop\":{},\"wwvb_status\":{}}}",
        settings.enabled,
        settings.start,
        settings.stop,
        STATUS.load(Relaxed)
    )
}

pub fn pwm_config() -> Config {
    // clk_sys is the same 150 MHz enforced by the PPS capture setup.
    let mut cfg = Config::default();
    cfg.top = 2499;
    cfg.invert_b = true;
    cfg.compare_b = 2500;
    cfg
}

#[embassy_executor::task]
pub async fn task(mut pwm: Pwm<'static>) {
    let mut envelope = Envelope::default();
    let mut on = false;
    let mut config = pwm_config();
    let mut previous = None;
    let mut allowed = false;
    loop {
        let settings = schedule();
        let mut next_on = false;
        let status = if !settings.enabled {
            envelope.carrier(None);
            0
        } else {
            let (selected, zone) = crate::SHARED.lock(|s| {
                let s = s.borrow();
                (s.clock.selected(crate::now_ns()), s.timezone)
            });
            if selected.quality != Quality::Pps {
                envelope.carrier(None);
                1
            } else if !settings.all_day() && !zone.valid {
                envelope.carrier(None);
                2
            } else if let Some(utc) = selected.ns() {
                let second = utc.div_euclid(NS);
                let key = (settings, zone.zone, second);
                if previous != Some(key) {
                    previous = Some(key);
                    allowed = settings.allows(second, zone.zone);
                }
                next_on = envelope.carrier(allowed.then_some(utc));
                if !allowed {
                    3
                } else if envelope.active() {
                    5
                } else {
                    4
                }
            } else {
                envelope.carrier(None);
                1
            }
        };
        STATUS.store(status, Relaxed);
        if on != next_on {
            on = next_on;
            config.compare_a = if on { 1250 } else { 0 };
            config.compare_b = if on { 1250 } else { 2500 };
            pwm.set_config(&config);
        }
        if settings.enabled {
            // Hardware generates the carrier. The executor only follows the slow envelope.
            select(Timer::after_millis(5), CHANGED.wait()).await;
        } else {
            CHANGED.wait().await;
        }
    }
}
