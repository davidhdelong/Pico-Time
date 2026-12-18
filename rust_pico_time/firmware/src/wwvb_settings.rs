//! Runtime settings for the NTP-fed broadcaster. Core 0 owns EEPROM writes.
use core::cell::RefCell;
use embassy_sync::{
    blocking_mutex::{
        raw::{CriticalSectionRawMutex, ThreadModeRawMutex},
        Mutex,
    },
    mutex::Mutex as AsyncMutex,
    signal::Signal,
};
use embassy_time::{with_timeout, Timer};
use embedded_hal_async::i2c::I2c;
use pico_time_core::timezone_policy;

use pico_time_core::wwvb_settings::{decode, encode, RtcInput, Settings, RECORD};
pub use pico_time_core::wwvb_settings::{Wifi, BODY_LIMIT};

// Two independent page-aligned records. The CRC is written with the final page.
const SLOTS: [u16; 2] = [0x0c00, 0x0cc0];

pub fn default_wifi() -> Wifi {
    Wifi {
        ssid: heapless::String::try_from(crate::WIFI_SSID).unwrap(),
        password: heapless::String::try_from(crate::WIFI_PASSWORD).unwrap(),
        auth: crate::WIFI_AUTH_NAME,
    }
}

fn defaults() -> Settings {
    Settings {
        wifi: default_wifi(),
        zone: timezone_policy::Policy::new(crate::TIMEZONE_CONFIG)
            .view()
            .zone,
        rtc_input: RtcInput::default(),
        servers: heapless::Vec::from_slice(&[crate::wwvb_client::DEFAULT_SERVER.into()]).unwrap(),
    }
}

static ACTIVE: Mutex<CriticalSectionRawMutex, RefCell<Option<Settings>>> =
    Mutex::new(RefCell::new(None));
static WIFI_DELAY: Mutex<CriticalSectionRawMutex, RefCell<Option<(u64, Wifi)>>> =
    Mutex::new(RefCell::new(None));
static SAVE_LOCK: AsyncMutex<ThreadModeRawMutex, ()> = AsyncMutex::new(());
static REQUEST: Signal<CriticalSectionRawMutex, Option<Settings>> = Signal::new();
static RESPONSE: Signal<CriticalSectionRawMutex, bool> = Signal::new();

pub fn settings() -> Settings {
    ACTIVE.lock(|s| s.borrow().clone()).unwrap_or_else(defaults)
}

pub fn rtc_input() -> RtcInput {
    ACTIVE.lock(|s| s.borrow().as_ref().map_or_else(RtcInput::default, |s| s.rtc_input))
}

pub fn zone() -> u16 {
    ACTIVE
        .lock(|s| s.borrow().as_ref().map(|config| config.zone))
        .unwrap_or_else(|| {
            timezone_policy::Policy::new(crate::TIMEZONE_CONFIG)
                .view()
                .zone
        })
}

pub fn wifi() -> Wifi {
    WIFI_DELAY.lock(|pending| {
        let mut pending = pending.borrow_mut();
        if let Some((until, previous)) = pending.as_ref() {
            if crate::now_ns() < *until {
                return previous.clone();
            }
            *pending = None;
        }
        settings().wifi
    })
}

pub async fn save(body: &[u8]) -> Option<bool> {
    let _guard = SAVE_LOCK.lock().await;
    let next = Settings::parse(body, Some(&settings()))?;
    REQUEST.signal(Some(next));
    Some(RESPONSE.wait().await)
}

pub async fn reset() -> bool {
    let _guard = SAVE_LOCK.lock().await;
    REQUEST.signal(None);
    RESPONSE.wait().await
}

pub fn has_saved_settings() -> bool {
    ACTIVE.lock(|s| s.borrow().is_some())
}

async fn read(bus: &crate::SharedRtcBus, address: u16) -> Option<[u8; RECORD]> {
    let mut bytes = [0; RECORD];
    let mut bus = bus.lock().await;
    with_timeout(
        crate::RTC_DEADLINE,
        bus.write_read(crate::WWVB_EEPROM_ADDR, &address.to_be_bytes(), &mut bytes),
    )
    .await
    .ok()?
    .ok()?;
    Some(bytes)
}

async fn latest(bus: &crate::SharedRtcBus) -> Option<Option<(usize, u32, Settings)>> {
    let mut best: Option<(usize, u32, Settings)> = None;
    for (slot, addr) in SLOTS.into_iter().enumerate() {
        if let Some((seq, value)) = decode(&read(bus, addr).await?) {
            if best
                .as_ref()
                .is_none_or(|&(_, old, _)| (seq.wrapping_sub(old) as i32) > 0)
            {
                best = Some((slot, seq, value));
            }
        }
    }
    Some(best)
}

pub async fn restore(bus: &crate::SharedRtcBus) {
    if let Some(Some((_, _, config))) = latest(bus).await {
        ACTIVE.lock(|s| *s.borrow_mut() = Some(config));
    }
}

async fn persist(bus: &crate::SharedRtcBus, config: &Settings) -> Option<()> {
    let _guard = crate::eeprom::TRANSACTION.lock().await;
    let current = latest(bus).await?;
    if current.as_ref().is_some_and(|(_, _, old)| old == config) {
        return Some(());
    }
    let (slot, seq) = current.map_or((0, 1), |(slot, seq, _)| (1 - slot, seq.wrapping_add(1)));
    let bytes = encode(seq, config)?;
    for (page, chunk) in bytes.chunks_exact(32).enumerate() {
        write_page(bus, SLOTS[slot] + (page as u16 * 32), chunk).await?;
    }
    (read(bus, SLOTS[slot]).await? == bytes).then_some(())
}

async fn write_page(bus: &crate::SharedRtcBus, address: u16, bytes: &[u8]) -> Option<()> {
    let mut frame = [0; 34];
    frame[..2].copy_from_slice(&address.to_be_bytes());
    frame[2..].copy_from_slice(bytes);
    {
        let mut bus = bus.lock().await;
        with_timeout(
            crate::RTC_DEADLINE,
            bus.write(crate::WWVB_EEPROM_ADDR, &frame),
        )
        .await
        .ok()?
        .ok()?;
    }
    Timer::after_millis(10).await;
    Some(())
}

async fn erase(bus: &crate::SharedRtcBus) -> Option<()> {
    let _guard = crate::eeprom::TRANSACTION.lock().await;
    crate::wwvb::configure(Default::default());
    // Invalidate the schedule before erasing network settings.
    let pages = crate::wwvb::SLOT_ADDRESSES
        .into_iter()
        .chain(SLOTS.into_iter().flat_map(|slot| {
            (0..RECORD as u16)
                .step_by(32)
                .map(move |offset| slot + offset)
        }));
    let mut complete = true;
    for address in pages {
        let mut actual = [0; 32];
        let mut device = bus.lock().await;
        let read = with_timeout(
            crate::RTC_DEADLINE,
            device.write_read(crate::WWVB_EEPROM_ADDR, &address.to_be_bytes(), &mut actual),
        )
        .await;
        drop(device);
        if matches!(read, Ok(Ok(()))) && actual == [0xff; 32] {
            continue;
        }
        if write_page(bus, address, &[0xff; 32]).await.is_none() {
            complete = false;
            continue;
        }
        let mut device = bus.lock().await;
        let result = with_timeout(
            crate::RTC_DEADLINE,
            device.write_read(crate::WWVB_EEPROM_ADDR, &address.to_be_bytes(), &mut actual),
        )
        .await;
        complete &= matches!(result, Ok(Ok(()))) && actual == [0xff; 32];
    }
    complete.then_some(())
}

#[embassy_executor::task]
pub async fn task(bus: &'static crate::SharedRtcBus) {
    loop {
        let next = REQUEST.wait().await;
        let previous = settings();
        let saved = match &next {
            Some(config) => persist(bus, config).await.is_some(),
            None => erase(bus).await.is_some(),
        };
        if saved {
            let applied = next.clone().unwrap_or_else(defaults);
            if applied.wifi != previous.wifi {
                let until = crate::now_ns() + 3_000_000_000;
                WIFI_DELAY.lock(|s| *s.borrow_mut() = Some((until, previous.wifi)));
            }
            let server_changed = applied.servers != previous.servers;
            ACTIVE.lock(|s| *s.borrow_mut() = next);
            if server_changed {
                crate::wwvb_client::reset_ntp();
            }
        }
        RESPONSE.signal(saved);
    }
}
