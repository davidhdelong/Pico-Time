//! Core 0 owns the output and the EEPROM journal. HTTP runs on core 1.
use core::sync::atomic::{AtomicU8, Ordering::Relaxed};

use embassy_rp::{
    gpio::Level,
    peripherals::PIO2,
    pio::{Config, Pin, Pio},
};
use embassy_sync::{
    blocking_mutex::raw::{CriticalSectionRawMutex, ThreadModeRawMutex},
    mutex::Mutex,
    signal::Signal,
};
use embassy_time::{Duration, with_timeout};
use pico_time_core::wwvb_storage::{restore_trigger, save_trigger};

use crate::eeprom::{Eeprom, TRANSACTION};

const SLOTS: [u16; 2] = [0x0f80, 0x0fa0];
const UNVERIFIED: u8 = 0;
const DISABLED: u8 = 1;
const ENABLED: u8 = 2;
static OUTPUT: AtomicU8 = AtomicU8::new(UNVERIFIED);
static SAVE_LOCK: Mutex<ThreadModeRawMutex, ()> = Mutex::new(());
static REQUEST: Signal<CriticalSectionRawMutex, bool> = Signal::new();
static RESPONSE: Signal<CriticalSectionRawMutex, bool> = Signal::new();

pub fn state() -> (bool, bool) {
    let output = OUTPUT.load(Relaxed);
    (output == ENABLED, output != UNVERIFIED)
}

pub async fn save(enabled: bool) -> bool {
    let _lock = SAVE_LOCK.lock().await;
    REQUEST.signal(enabled);
    RESPONSE.wait().await
}

#[embassy_executor::task]
pub async fn task(
    mut pio: Pio<'static, PIO2>,
    output: Pin<'static, PIO2>,
    config: Config<'static, PIO2>,
    bus: &'static crate::SharedRtcBus,
) {
    let mut eeprom = Eeprom(bus, SLOTS);
    let mut apply = |enabled| {
        if state() != (enabled, true) {
            pio.sm0.set_enable(false);
            pio.sm0.restart();
            pio.sm0.set_pins(Level::Low, &[&output]);
            if enabled {
                // set_config jumps back to the first instruction, which waits for a low.
                pio.sm0.set_config(&config);
                pio.sm0.set_enable(true);
            }
            OUTPUT.store(if enabled { ENABLED } else { DISABLED }, Relaxed);
        }
    };
    loop {
        if OUTPUT.load(Relaxed) == UNVERIFIED {
            let _lock = TRANSACTION.lock().await;
            if let Ok(enabled) = restore_trigger(&mut eeprom).await {
                apply(enabled);
            }
        }
        let enabled = if OUTPUT.load(Relaxed) == UNVERIFIED {
            match with_timeout(Duration::from_secs(1), REQUEST.wait()).await {
                Ok(enabled) => enabled,
                Err(_) => continue,
            }
        } else {
            REQUEST.wait().await
        };
        let verified = {
            let _lock = TRANSACTION.lock().await;
            !crate::eeprom::settings_resetting() && save_trigger(&mut eeprom, enabled).await
        };
        if verified {
            apply(enabled);
        }
        RESPONSE.signal(verified);
    }
}
