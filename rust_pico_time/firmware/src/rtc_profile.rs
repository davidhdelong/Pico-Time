//! Core 0 applies the profile between RTC transactions, never during a trim.
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use embassy_sync::{
    blocking_mutex::raw::{CriticalSectionRawMutex, ThreadModeRawMutex},
    mutex::Mutex,
    signal::Signal,
};
use embassy_time::{with_timeout, Duration, Timer};
use pico_time_core::{
    trim32k::ResetReason,
    wwvb_storage::{restore_rtc_type, save_rtc_type, RtcType},
};

use crate::eeprom::{Eeprom, TRANSACTION};

const SLOTS: [u16; 2] = [0x0e80, 0x0ea0];

#[derive(Clone, Copy)]
pub enum Request {
    Set(RtcType),
    Reset,
}

static CURRENT: AtomicU8 = AtomicU8::new(RtcType::Unknown as u8);
static RESETTING: AtomicBool = AtomicBool::new(false);
static LOCK: Mutex<ThreadModeRawMutex, ()> = Mutex::new(());
static REQUEST: Signal<CriticalSectionRawMutex, Request> = Signal::new();
static RESPONSE: Signal<CriticalSectionRawMutex, bool> = Signal::new();

pub fn resetting() -> bool {
    RESETTING.load(Relaxed)
}

pub fn current() -> RtcType {
    RtcType::from_byte(CURRENT.load(Relaxed)).unwrap_or_default()
}

fn apply(profile: RtcType) {
    let changed = current() != profile;
    CURRENT.store(profile as u8, Relaxed);
    crate::state(|s| {
        s.aging_config = crate::AGING_CONFIG;
        s.aging_config.enabled &= profile != RtcType::Unknown;
        if profile == RtcType::Mems {
            s.aging_config.ppm_per_lsb = 0.12;
            s.aging_config.invert = false;
            s.aging_config.max_step = s.aging_config.max_step.min(1);
        }
        if changed {
            s.clock.invalidate_rtc();
            s.rtc_drift = Default::default();
            s.signal.reset();
            s.signal.rate.enabled = crate::rtc_uses_32k();
            crate::reset_trim(s, ResetReason::TrimChanged);
        }
    });
    crate::notify_indicators();
}

pub async fn restore(bus: &'static crate::SharedRtcBus) {
    let _guard = TRANSACTION.lock().await;
    let profile = restore_rtc_type(&mut Eeprom(bus, SLOTS))
        .await
        .unwrap_or_default();
    apply(profile);
}

pub async fn request(request: Request) -> bool {
    let _guard = LOCK.lock().await;
    if resetting() {
        return false;
    }
    REQUEST.signal(request);
    RESPONSE.wait().await
}

pub async fn service(bus: &'static crate::SharedRtcBus) {
    let Ok(request) = with_timeout(Duration::from_secs(1), REQUEST.wait()).await else {
        return;
    };
    match request {
        Request::Set(profile) => {
            let _guard = TRANSACTION.lock().await;
            let saved = save_rtc_type(&mut Eeprom(bus, SLOTS), profile).await;
            if saved {
                apply(profile);
            }
            RESPONSE.signal(saved);
        }
        Request::Reset => {
            RESETTING.store(true, Relaxed);
            let _guard = TRANSACTION.lock().await;
            let mut verified = true;
            for page in SLOTS.into_iter().chain([
                0x0f00, 0x0f20, // L76K GNSS constellation journal
                0x0f80, 0x0fa0, // PPS test-output journal
                0x0fc0, 0x0fe0, // Shared WWVB schedule journal
            ]) {
                verified &= crate::eeprom::erase_page(bus, page).await;
            }
            // Failed resets can leave a partial erase. Hold back automatic
            // trim until a profile is explicitly set again.
            apply(RtcType::Unknown);
            #[cfg(feature = "wwvb")]
            crate::wwvb::configure(Default::default());
            RESPONSE.signal(verified);
            if verified {
                Timer::after_secs(3).await;
                let _ = embassy_rp::rom_data::reboot(0x100, 100, 0, 0);
            }
            RESETTING.store(false, Relaxed);
        }
    }
}
