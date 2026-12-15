//! The GNSS task on core 0 owns UART configuration and persistent settings.
use core::sync::atomic::{AtomicU16, Ordering::Relaxed};
use embassy_sync::{
    blocking_mutex::raw::{CriticalSectionRawMutex, ThreadModeRawMutex},
    mutex::Mutex,
    signal::Signal,
};
use embassy_time::{Duration, Timer, with_timeout};
use pico_time_core::{
    constellation::{self, F10_SUPPORTED, L76K_SUPPORTED},
    gnss::Ubx,
    ubx::Event,
    wwvb_storage::{restore_constellations, save_constellations},
};

use crate::{
    eeprom::{Eeprom, TRANSACTION},
    gps_uart::TimestampedUart,
};

const F10: bool = cfg!(feature = "ubx");
pub const SUPPORTED: u8 = if F10 { F10_SUPPORTED } else { L76K_SUPPORTED };
const SLOTS: [u16; 2] = if F10 {
    [0x0f40, 0x0f60]
} else {
    [0x0f00, 0x0f20]
};
static SETTINGS: AtomicU16 = AtomicU16::new(0);
static SAVE_LOCK: Mutex<ThreadModeRawMutex, ()> = Mutex::new(());
pub static REQUEST: Signal<CriticalSectionRawMutex, u8> = Signal::new();
pub static RESPONSE: Signal<CriticalSectionRawMutex, Result<Applied, ()>> = Signal::new();

#[derive(Clone, Copy, PartialEq)]
#[repr(u8)]
pub enum Applied {
    ReceiverDefault = 1,
    Pending = 2,
    Confirmed = 3,
    Sent = 4,
    ApplyFailed = 5,
    EepromUnavailable = 6,
}

pub fn state() -> (u8, &'static str) {
    let value = SETTINGS.load(Relaxed);
    let status = match (value >> 8) as u8 {
        x if x == Applied::ReceiverDefault as u8 => "RECEIVER_DEFAULT",
        x if x == Applied::Pending as u8 => "APPLYING",
        x if x == Applied::Confirmed as u8 => "RECEIVER_CONFIRMED",
        x if x == Applied::Sent as u8 => "COMMAND_SENT",
        x if x == Applied::ApplyFailed as u8 => "RECEIVER_UNCONFIRMED",
        x if x == Applied::EepromUnavailable as u8 => "EEPROM_UNAVAILABLE",
        _ => "STARTING",
    };
    (value as u8, status)
}

fn publish(mask: u8, status: Applied) {
    SETTINGS.store(u16::from(mask) | (u16::from(status as u8) << 8), Relaxed);
}

pub async fn save(mask: u8) -> Result<Applied, ()> {
    let _lock = SAVE_LOCK.lock().await;
    REQUEST.signal(mask);
    RESPONSE.wait().await
}

pub async fn restore(bus: &'static crate::SharedRtcBus, uart: &mut TimestampedUart) {
    let saved = {
        let _lock = TRANSACTION.lock().await;
        restore_constellations(&mut Eeprom(bus, SLOTS)).await
    };
    match saved {
        Ok(Some(mask)) if constellation::valid(mask, F10) => {
            apply(uart, mask).await;
        }
        Ok(None) => publish(0, Applied::ReceiverDefault),
        _ => publish(0, Applied::EepromUnavailable),
    }
}

pub async fn store_and_apply(
    bus: &'static crate::SharedRtcBus,
    uart: &mut TimestampedUart,
    mask: u8,
) -> (Result<Applied, ()>, bool) {
    let verified = {
        let _lock = TRANSACTION.lock().await;
        !crate::eeprom::settings_resetting() && save_constellations(&mut Eeprom(bus, SLOTS), mask).await
    };
    if !verified {
        return (Err(()), false);
    }
    let current = SETTINGS.load(Relaxed);
    if current as u8 == mask {
        match (current >> 8) as u8 {
            x if x == Applied::Confirmed as u8 => return (Ok(Applied::Confirmed), false),
            x if x == Applied::Sent as u8 => return (Ok(Applied::Sent), false),
            _ => {}
        }
    }
    (Ok(apply(uart, mask).await), true)
}

async fn apply(uart: &mut TimestampedUart, mask: u8) -> Applied {
    publish(mask, Applied::Pending);
    crate::state(|s| {
        s.clock.gnss_reconfigured(crate::now_ns());
        s.ubx_pvt = None;
        s.ubx_sat = Default::default();
        s.ubx_sat_updated_ns = 0;
        s.gga = None;
        s.gga_updated_ns = 0;
        s.navigation = Default::default();
    });
    crate::notify_indicators();

    let result = if F10 {
        match constellation::f10_payload(mask) {
            Some(payload) if crate::ubx_send(uart, 6, 0x8a, &payload).await => {
                let ack = with_timeout(Duration::from_millis(1500), async {
                    let mut parser = Ubx::new();
                    loop {
                        match uart.receive().await {
                            Ok(byte) => {
                                if let Some(Event::Ack {
                                    accepted,
                                    class: 6,
                                    id: 0x8a,
                                }) = parser.feed_event(byte.byte)
                                {
                                    break accepted;
                                }
                            }
                            Err(()) => parser.reset(),
                        }
                    }
                })
                .await;
                // CFG-SIGNAL can restart the receiver navigation engine.
                Timer::after_millis(500).await;
                if ack == Ok(true) {
                    Applied::Confirmed
                } else {
                    Applied::ApplyFailed
                }
            }
            _ => Applied::ApplyFailed,
        }
    } else {
        match constellation::l76k_command(mask) {
            Some(command) if crate::nmea_send(uart, command).await => Applied::Sent,
            _ => Applied::ApplyFailed,
        }
    };
    publish(mask, result);
    result
}
