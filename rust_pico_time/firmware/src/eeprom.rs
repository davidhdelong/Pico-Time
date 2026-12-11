//! Shared AT24C32 I/O. Settings tasks run on core 0.
use embassy_sync::{blocking_mutex::raw::ThreadModeRawMutex, mutex::Mutex};
use embassy_time::{Timer, with_timeout};
use embedded_hal_async::i2c::I2c as _;
use pico_time_core::wwvb_storage::{PageRecord, RECORD_BYTES, Storage};

pub static TRANSACTION: Mutex<ThreadModeRawMutex, ()> = Mutex::new(());

pub struct Eeprom(pub &'static crate::SharedRtcBus, pub [u16; 2]);

impl Storage for Eeprom {
    async fn read(&mut self, slot: usize) -> Option<PageRecord> {
        let mut bytes = [0; RECORD_BYTES];
        let address = self.1[slot].to_be_bytes();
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
        bytes[..2].copy_from_slice(&self.1[slot].to_be_bytes());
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
