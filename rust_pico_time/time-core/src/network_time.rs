//! Bounded unicast NTP client and battery-backed calendar holdover.
use crate::NS;

const NTP_UNIX_DELTA: u64 = 2_208_988_800;
pub const MIN_UTC: i64 = 1_735_689_600; // 2025-01-01
pub const MAX_UTC: i64 = 2_556_144_000; // End of embedded WWVB rules.
const NTP_FRESH_NS: u64 = 60 * NS as u64;
const HOLDOVER_NS: u64 = 86_400 * NS as u64;

#[derive(Clone, Copy)]
pub struct Anchor {
    pub mono_ns: u64,
    pub utc_ns: i64,
}

impl Anchor {
    pub fn at(self, now: u64) -> Option<i64> {
        self.utc_ns.checked_add(i64::try_from(now.checked_sub(self.mono_ns)?).ok()?)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Ntp,
    Holdover,
    RtcOnly,
    Unavailable,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Self::Ntp => "NTP synchronized",
            Self::Holdover => "RTC holdover",
            Self::RtcOnly => "RTC display only",
            Self::Unavailable => "Waiting for time",
        }
    }
}

#[derive(Default)]
pub struct Clock {
    pub ntp: Option<Anchor>,
    pub rtc: Option<Anchor>,
    pub rtc_verified: bool,
}

impl Clock {
    pub fn ntp_at(&self, now: u64) -> Option<i64> {
        self.ntp.filter(|a| now.saturating_sub(a.mono_ns) < NTP_FRESH_NS)?.at(now)
    }

    pub fn select(&self, now: u64) -> (Source, Option<i64>) {
        if let Some(utc) = self.ntp_at(now) {
            return (Source::Ntp, Some(utc));
        }
        if let Some(utc) = self.rtc.filter(|a| now.saturating_sub(a.mono_ns) < 2 * NS as u64)
            .and_then(|a| a.at(now))
        {
            let qualified = self.rtc_verified
                && self.ntp.is_some_and(|a| now.saturating_sub(a.mono_ns) < HOLDOVER_NS);
            return (if qualified { Source::Holdover } else { Source::RtcOnly }, Some(utc));
        }
        (Source::Unavailable, None)
    }
}

pub fn request(cookie: [u8; 8]) -> [u8; 48] {
    let mut packet = [0; 48];
    packet[0] = 0x23; // Version 4, client.
    packet[40..48].copy_from_slice(&cookie);
    packet
}

fn timestamp(bytes: &[u8]) -> Option<i64> {
    let seconds = u32::from_be_bytes(bytes[..4].try_into().ok()?) as u64;
    let fraction = u32::from_be_bytes(bytes[4..8].try_into().ok()?) as u64;
    if seconds == 0 && fraction == 0 {
        return None;
    }
    // Select the era intersecting the supported calendar window.
    let unfolded = if seconds < (MIN_UTC as u64 + NTP_UNIX_DELTA) {
        seconds + (1 << 32)
    } else {
        seconds
    };
    let utc = unfolded.checked_sub(NTP_UNIX_DELTA)? as i64;
    (MIN_UTC..MAX_UTC).contains(&utc).then_some(utc * NS + ((fraction * NS as u64) >> 32) as i64)
}

pub fn reply(packet: &[u8], cookie: [u8; 8], rtt_ns: u64) -> Option<i64> {
    if packet.len() < 48 || packet[0] >> 6 == 3 || !matches!((packet[0] >> 3) & 7, 3 | 4)
        || packet[0] & 7 != 4 || !(1..=15).contains(&packet[1])
        || packet[24..32] != cookie || rtt_ns > 250_000_000
    {
        return None;
    }
    let received = timestamp(&packet[32..40])?;
    let transmitted = timestamp(&packet[40..48])?;
    let processing: u64 = transmitted.checked_sub(received)?.try_into().ok()?;
    let network = rtt_ns.checked_sub(processing)?;
    Some(transmitted + (network / 2) as i64)
}
