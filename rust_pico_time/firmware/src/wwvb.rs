//! Core 0 owns the transmitter and EEPROM. Core 1 submits schedule saves.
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
use embedded_hal_async::i2c::I2c as _;
use pico_time_core::{
    timing::Quality,
    wwvb::{Envelope, Schedule},
    wwvb_storage::{self, PageRecord, Storage, RECORD_BYTES},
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
const SLOT_ADDRESSES: [u16; 2] = [0x0fc0, 0x0fe0];

pub async fn save(schedule: Schedule) -> bool {
    let _guard = SAVE_LOCK.lock().await;
    SAVE_REQUEST.signal(schedule);
    SAVE_RESULT.wait().await
}

struct Eeprom(&'static crate::SharedRtcBus);

impl Storage for Eeprom {
    async fn read(&mut self, slot: usize) -> Option<PageRecord> {
        let mut bytes = [0; RECORD_BYTES];
        let address = SLOT_ADDRESSES[slot].to_be_bytes();
        let mut bus = self.0.lock().await;
        with_timeout(
            crate::RTC_DEADLINE,
            bus.write_read(crate::WWVB_EEPROM_ADDR, &address, &mut bytes),
        )
        .await
        .ok()?
        .ok()?;
        Some(bytes)
    }

    async fn write(&mut self, slot: usize, record: &PageRecord) {
        let mut bytes = [0; 2 + RECORD_BYTES];
        bytes[..2].copy_from_slice(&SLOT_ADDRESSES[slot].to_be_bytes());
        bytes[2..].copy_from_slice(record);
        {
            let mut bus = self.0.lock().await;
            let _ = with_timeout(
                crate::RTC_DEADLINE,
                bus.write(crate::WWVB_EEPROM_ADDR, &bytes),
            )
            .await;
        }
        // Wait out the EEPROM's internal programming cycle with the RTC bus free.
        Timer::after_millis(10).await;
    }
}

#[embassy_executor::task]
pub async fn storage_task(bus: &'static crate::SharedRtcBus) {
    let mut eeprom = Eeprom(bus);
    let mut needs_restore = true;
    loop {
        if needs_restore {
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
        let verified = wwvb_storage::save(&mut eeprom, request).await;
        if verified {
            configure(request);
            needs_restore = false;
        }
        SAVE_RESULT.signal(verified);
    }
}

fn configure(schedule: Schedule) {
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
            let (selected, zone) = crate::SHARED.lock(|s| {
                let s = s.borrow();
                (s.clock.selected(crate::now_ns()), s.timezone)
            });
            if !settings.accepts_clock(selected.quality) {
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
                    if selected.quality == Quality::RtcSqw {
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
