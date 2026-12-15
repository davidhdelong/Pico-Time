//! Core 0 owns the transmitter and EEPROM. Core 1 submits schedule saves.
#[cfg(not(feature = "wwvb-client"))]
use pico_time_core::timing::Quality;
use core::fmt::Write;
use core::sync::atomic::{AtomicU32, AtomicU8, Ordering::Relaxed};
use embassy_futures::select::select;
use embassy_rp::pwm::{Config, Pwm};
use embassy_sync::{
    blocking_mutex::raw::{CriticalSectionRawMutex, ThreadModeRawMutex},
    mutex::Mutex,
    signal::Signal,
};
use embassy_time::{with_timeout, Timer};
use pico_time_core::{
    wwvb::{Envelope, Schedule},
    wwvb_storage,
    NS,
};

static CONFIG: AtomicU32 = AtomicU32::new(0);
static STATUS: AtomicU8 = AtomicU8::new(0);
static CHANGED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

// Only one HTTP worker can own the request/result pair at a time.
static SAVE_LOCK: Mutex<ThreadModeRawMutex, ()> = Mutex::new(());
static SAVE_REQUEST: Signal<CriticalSectionRawMutex, Schedule> = Signal::new();
static SAVE_RESULT: Signal<CriticalSectionRawMutex, bool> = Signal::new();

// AT24C32 pages are 32 bytes. The legacy leap-data cache used offset zero.
pub const SLOT_ADDRESSES: [u16; 2] = [0x0fc0, 0x0fe0];

pub async fn save(schedule: Schedule) -> bool {
    let _guard = SAVE_LOCK.lock().await;
    SAVE_REQUEST.signal(schedule);
    SAVE_RESULT.wait().await
}

#[embassy_executor::task]
pub async fn storage_task(bus: &'static crate::SharedRtcBus) {
    use crate::eeprom::{Eeprom, TRANSACTION};
    let mut eeprom = Eeprom(bus, SLOT_ADDRESSES);
    let mut needs_restore = true;
    loop {
        if needs_restore {
            let _lock = TRANSACTION.lock().await;
            if let Ok(saved) = wwvb_storage::try_restore(&mut eeprom).await {
                if let Some(schedule) = saved {
                    configure(schedule);
                }
                needs_restore = false;
            }
        }
        let request = if needs_restore {
            match with_timeout(
                embassy_time::Duration::from_millis(250),
                SAVE_REQUEST.wait(),
            )
            .await
            {
                Ok(request) => request,
                Err(_) => continue,
            }
        } else {
            SAVE_REQUEST.wait().await
        };
        let verified = {
            let _lock = TRANSACTION.lock().await;
            !crate::eeprom::settings_resetting() && wwvb_storage::save(&mut eeprom, request).await
        };
        if verified {
            configure(request);
            needs_restore = false;
        }
        SAVE_RESULT.signal(verified);
    }
}

pub fn configure(schedule: Schedule) {
    CONFIG.store(
        u32::from(schedule.start)
            | (u32::from(schedule.stop) << 11)
            | (u32::from(schedule.enabled) << 22)
            | (u32::from(schedule.holdover) << 23),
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
        holdover: packed & (1 << 23) != 0,
    }
}

pub fn append_health(out: &mut impl Write) -> core::fmt::Result {
    let settings = schedule();
    write!(
        out,
        ",\"wwvb_enabled\":{},\"wwvb_holdover\":{},\"wwvb_start\":{},\"wwvb_stop\":{},\"wwvb_status\":{}}}",
        settings.enabled,
        settings.holdover,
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
            let now = crate::now_ns();
            let (utc, permitted, holdover, zone) = crate::SHARED.lock(|s| {
                let s = s.borrow();
                #[cfg(feature = "wwvb-client")]
                {
                    use pico_time_core::network_time::Source;
                    let (source, utc) = crate::wwvb_client::time(now);
                    let holdover = source == Source::Holdover;
                    let mut zone = s.timezone;
                    zone.zone = crate::wwvb_settings::zone();
                    zone.valid = true;
                    (utc, source == Source::Ntp || (settings.holdover && holdover), holdover, zone)
                }
                #[cfg(not(feature = "wwvb-client"))]
                {
                    let selected = s.clock.selected(now);
                    (selected.ns(), settings.accepts_clock(selected.quality),
                     selected.quality == Quality::RtcSqw, s.timezone)
                }
            });
            if !permitted {
                envelope.carrier(None);
                1
            } else if !settings.all_day() && !zone.valid {
                envelope.carrier(None);
                2
            } else if let Some(utc) = utc {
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
                    if holdover {
                        7
                    } else {
                        5
                    }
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
