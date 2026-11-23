//! C-compatible indicator policy. PPS phase is UTC odd/even, never boot-relative.
use crate::{civil, clock::Clock, timing::Quality, NS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    Pps,
    Rtc,
}
impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::Pps => "BLINK",
            Self::Rtc => "SOLID",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Indicators {
    pub mode: Mode,
    pub on: bool,
    pub colon_on: bool,
    pub utc_seconds: Option<i64>,
    pub edge_ns: u64,
}

impl Indicators {
    pub fn snapshot(clock: &Clock, now: u64) -> Self {
        let selected = clock.selected(now);
        let mut value = match selected.quality {
            Quality::Pps => {
                let epoch = if clock.raw_pps_locked(now) {
                    clock.pps_epoch()
                } else {
                    selected.ns().map(|t| t / NS)
                };
                Self {
                    mode: Mode::Off,
                    on: false,
                    colon_on: epoch.is_some_and(|s| s & 1 != 0),
                    utc_seconds: epoch,
                    edge_ns: clock.last_pps,
                }
            }
            Quality::RtcSqw | Quality::CoarseRtc => Self {
                mode: Mode::Rtc,
                on: true,
                colon_on: true,
                utc_seconds: clock.utc_ns(now).map(|t| t / NS),
                edge_ns: clock.rtc_mono,
            },
            _ => Self {
                mode: Mode::Off,
                on: false,
                colon_on: false,
                utc_seconds: clock.utc_ns(now).map(|t| t / NS),
                edge_ns: 0,
            },
        };
        // The C onboard LED indicates raw UTC/PPS validity and PLL, while the colon
        // additionally requires selected PPS quality. They can intentionally
        // differ while the served UTC is slewing through a large correction.
        if clock.raw_pps_locked(now) {
            value.mode = Mode::Pps;
            value.on = clock.pps_epoch().is_some_and(|s| s & 1 != 0);
            value.edge_ns = clock.last_pps;
        }
        value
    }

    /// Timezone offset is presentation only. It cannot change indicator phase.
    /// Match the C TM1637 driver: 00:00 without a colon when time is invalid.
    pub fn digits(self, offset_seconds: i32) -> [u8; 4] {
        const SEG: [u8; 10] = [0x3f, 0x06, 0x5b, 0x4f, 0x66, 0x6d, 0x7d, 0x07, 0x7f, 0x6f];
        let (_, _, _, h, m, _) = civil(self.utc_seconds.map_or(0, |t| t + offset_seconds as i64));
        [
            SEG[h as usize / 10],
            SEG[h as usize % 10] | if self.colon_on { 0x80 } else { 0 },
            SEG[m as usize / 10],
            SEG[m as usize % 10],
        ]
    }
}
