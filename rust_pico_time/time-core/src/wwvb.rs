//! Legacy WWVB amplitude code and local scheduling for the Pico transmitter.
//! The local timezone controls the schedule. The transmitted calendar is UTC.
use crate::{civil, epoch, timezone, timing::Quality};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Schedule {
    pub enabled: bool,
    pub holdover: bool,
    pub start: u16,
    pub stop: u16,
}

impl Schedule {
    pub const fn accepts_clock(self, quality: Quality) -> bool {
        matches!(quality, Quality::Pps) || (self.holdover && matches!(quality, Quality::RtcSqw))
    }

    pub const fn all_day(self) -> bool {
        self.start == self.stop
    }

    pub fn allows(self, utc: i64, zone: u16) -> bool {
        if !self.enabled || self.start >= 1440 || self.stop >= 1440 {
            return false;
        }
        if self.all_day() {
            return true;
        }
        let Some((offset, _)) = timezone::offset(zone, utc) else {
            return false;
        };
        let minute = ((utc + i64::from(offset)).rem_euclid(86_400) / 60) as u16;
        if self.start < self.stop {
            minute >= self.start && minute < self.stop
        } else {
            minute >= self.start || minute < self.stop
        }
    }

    pub fn parse_request(line: &[u8]) -> Option<Self> {
        fn minute(time: &[u8]) -> Option<u16> {
            let (h1, h2, m1, m2) = match time {
                &[h1, h2, b':', m1, m2] | &[h1, h2, m1, m2] => (h1, h2, m1, m2),
                _ => return None,
            };
            if ![h1, h2, m1, m2].iter().all(u8::is_ascii_digit) {
                return None;
            }
            let hour = 10 * (h1 - b'0') + h2 - b'0';
            let min = 10 * (m1 - b'0') + m2 - b'0';
            (hour < 24 && min < 60).then(|| u16::from(hour) * 60 + u16::from(min))
        }
        let fields = line.strip_prefix(b"PUT /api/wwvb/")?;
        let fields = fields
            .strip_suffix(b" HTTP/1.1\r\n")
            .or_else(|| fields.strip_suffix(b" HTTP/1.0\r\n"))?;
        let mut parts = fields.split(|b| *b == b'/');
        let enabled = match parts.next()? {
            b"0" => false,
            b"1" => true,
            _ => return None,
        };
        let start = minute(parts.next()?)?;
        let stop = minute(parts.next()?)?;
        let holdover = match parts.next() {
            None | Some(b"0") => false,
            Some(b"1") => true,
            _ => return None,
        };
        parts.next().is_none().then_some(Self {
            enabled,
            holdover,
            start,
            stop,
        })
    }
}

/// One reduced-carrier duration in tenths of a second per UTC second.
pub fn encode_minute(utc: i64) -> Option<[u8; 60]> {
    if !(1_577_836_800..2_556_144_000).contains(&utc) || utc % 60 != 0 {
        return None;
    }
    let (year, _, _, hour, minute, _) = civil(utc);
    let day = ((utc - epoch(year, 1, 1, 0, 0, 0)?) / 86_400 + 1) as u16;
    let zone = timezone::id_from_name("America/Denver")?;
    let noon = utc - utc % 86_400 + 43_200;
    let (_, dst_today) = timezone::offset(zone, noon)?;
    let dst_yesterday = timezone::offset(zone, noon - 86_400).map_or(dst_today, |t| t.1);
    let mut frame = [2; 60];
    for i in [0, 9, 19, 29, 39, 49, 59] {
        frame[i] = 8;
    }
    for (start, width, value) in [
        (1, 3, u16::from(minute / 10)),
        (5, 4, u16::from(minute % 10)),
        (12, 2, u16::from(hour / 10)),
        (15, 4, u16::from(hour % 10)),
        (22, 2, day / 100),
        (25, 4, day / 10 % 10),
        (30, 4, day % 10),
        (45, 4, year / 10 % 10),
        (50, 4, year % 10),
    ] {
        for i in 0..width {
            if value & (1 << (width - 1 - i)) != 0 {
                frame[start + i] = 5;
            }
        }
    }
    // Positive zero DUT1. The leap-second warning remains clear.
    frame[36] = 5;
    frame[38] = 5;
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    for (index, enabled) in [(55, leap), (57, dst_today), (58, dst_yesterday)] {
        if enabled {
            frame[index] = 5;
        }
    }
    Some(frame)
}

#[derive(Default)]
pub struct Envelope {
    last_attempt: Option<i64>,
    previous_ns: Option<i64>,
    frame: Option<[u8; 60]>,
}

impl Envelope {
    pub fn active(&self) -> bool {
        self.frame.is_some()
    }

    /// Sample qualified UTC from the timing core. A discontinuity aborts the
    /// frame and a partial minute cannot start a new one.
    pub fn carrier(&mut self, utc_ns: Option<i64>) -> bool {
        const MAX_GAP_NS: i64 = 50_000_000;
        let Some(now) = utc_ns else {
            self.previous_ns = None;
            self.frame = None;
            return false;
        };
        if self
            .previous_ns
            .is_some_and(|old| !(0..=MAX_GAP_NS).contains(&now.saturating_sub(old)))
        {
            self.frame = None;
        }
        self.previous_ns = Some(now);
        let second = now.div_euclid(crate::NS);
        let fraction = now.rem_euclid(crate::NS);
        let index = second.rem_euclid(60) as usize;
        if index == 0 && self.last_attempt != Some(second) {
            self.last_attempt = Some(second);
            self.frame = if fraction <= MAX_GAP_NS {
                encode_minute(second)
            } else {
                None
            };
        }
        self.frame
            .as_ref()
            .is_some_and(|f| fraction >= i64::from(f[index]) * 100_000_000)
    }
}
