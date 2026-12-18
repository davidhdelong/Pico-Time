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
        self.utc_ns
            .checked_add(i64::try_from(now.checked_sub(self.mono_ns)?).ok()?)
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

const WINDOW: usize = 32;
const DELAY_WINDOW: usize = 8;
const MAX_RATE_PPB: i64 = 100_000;
const STEP_NS: u64 = 500_000_000;
const SLEW_DIVISOR: i64 = 2_000; // 500 ppm maximum phase correction.

#[derive(Clone, Copy)]
pub struct Sample {
    pub anchor: Anchor,
    pub delay_ns: u64,
}

#[derive(Clone, Copy)]
pub struct Model {
    pub anchor: Anchor,
    pub last_valid_ns: u64,
    pub rate_ppb: i64,
    pub rate_learned: bool,
    pub phase_ns: i64,
    pub samples: usize,
    pub delay_ns: u64,
}

impl Model {
    pub const fn initial(anchor: Anchor) -> Self {
        Self {
            anchor,
            last_valid_ns: anchor.mono_ns,
            rate_ppb: 0,
            rate_learned: false,
            phase_ns: 0,
            samples: 0,
            delay_ns: 0,
        }
    }

    fn at(self, now: u64) -> Option<i64> {
        let elapsed = i64::try_from(now.checked_sub(self.anchor.mono_ns)?).ok()?;
        let rate = (elapsed / NS).checked_mul(self.rate_ppb)? + (elapsed % NS) * self.rate_ppb / NS;
        let max_slew = elapsed / SLEW_DIVISOR;
        self.anchor
            .at(now)?
            .checked_add(rate)?
            .checked_add(self.phase_ns.clamp(-max_slew, max_slew))
    }
}

#[derive(Default)]
pub struct Discipline {
    samples: [Option<Anchor>; WINDOW],
    delays: [Option<u64>; DELAY_WINDOW],
    next_sample: usize,
    next_delay: usize,
    suspect_ns: Option<i64>,
    model: Option<Model>,
    pub rejected: u32,
}

impl Discipline {
    /// Preserve the served phase during failover while starting a source-specific fit.
    pub fn from_model(model: Option<Model>) -> Self {
        Self { model, ..Self::default() }
    }

    pub fn observe(&mut self, sample: Sample) -> Option<Model> {
        let anchor = sample.anchor;
        let previous = self.model;
        if let Some(m) = previous {
            if anchor.mono_ns <= m.last_valid_ns {
                return None;
            }
            if anchor.mono_ns - m.last_valid_ns >= NTP_FRESH_NS {
                self.clear_samples();
                self.delays = [None; DELAY_WINDOW];
            }
        }
        self.delays[self.next_delay] = Some(sample.delay_ns);
        self.next_delay = (self.next_delay + 1) % DELAY_WINDOW;
        let minimum = self.delays.iter().flatten().copied().min()?;
        let predicted = previous
            .filter(|m| anchor.mono_ns - m.last_valid_ns < NTP_FRESH_NS)
            .and_then(|m| m.at(anchor.mono_ns));
        // Keep delayed replies out of the fit. A consistent reply can still
        // confirm the reference is reachable without altering phase or rate.
        if sample.delay_ns > minimum + (minimum / 2).max(20_000_000) {
            self.rejected = self.rejected.saturating_add(1);
            if predicted.is_some_and(|t| t.abs_diff(anchor.utc_ns) <= 100_000_000) {
                let updated = Model {
                    last_valid_ns: anchor.mono_ns,
                    ..previous?
                };
                self.model = Some(updated);
                return Some(updated);
            }
            return None;
        }

        let utc = match predicted {
            Some(predicted) if anchor.utc_ns.abs_diff(predicted) > STEP_NS => {
                let error = anchor.utc_ns - predicted;
                if !self
                    .suspect_ns
                    .is_some_and(|old| old.abs_diff(error) <= 50_000_000)
                {
                    self.suspect_ns = Some(error);
                    self.rejected = self.rejected.saturating_add(1);
                    return None;
                }
                self.clear_samples();
                anchor.utc_ns
            }
            Some(predicted) => predicted,
            None => anchor.utc_ns,
        };
        self.suspect_ns = None;
        self.samples[self.next_sample] = Some(anchor);
        self.next_sample = (self.next_sample + 1) % WINDOW;

        let count = self.samples.iter().flatten().count();
        let fit = self.fit_rate(anchor, count);
        let retained = previous.filter(|m| count > 1 && m.rate_learned);
        let rate = fit.or(retained.map(|m| m.rate_ppb)).unwrap_or(0);
        let mut phases = [0; 5];
        let used = count.min(phases.len());
        for (i, phase) in phases[..used].iter_mut().enumerate() {
            let old = self.samples[(self.next_sample + WINDOW - 1 - i) % WINDOW]?;
            let elapsed = (anchor.mono_ns - old.mono_ns) as i64;
            *phase = old.utc_ns + elapsed + elapsed * rate / NS - utc;
        }
        phases[..used].sort_unstable();
        let model = Model {
            anchor: Anchor {
                utc_ns: utc,
                ..anchor
            },
            last_valid_ns: anchor.mono_ns,
            rate_ppb: rate,
            rate_learned: fit.is_some() || retained.is_some(),
            phase_ns: phases[used / 2].clamp(-(STEP_NS as i64), STEP_NS as i64),
            samples: count,
            delay_ns: sample.delay_ns,
        };
        self.model = Some(model);
        Some(model)
    }

    fn clear_samples(&mut self) {
        self.samples = [None; WINDOW];
        self.next_sample = 0;
        self.suspect_ns = None;
    }

    fn fit_rate(&self, latest: Anchor, count: usize) -> Option<i64> {
        let oldest = self.samples.iter().flatten().map(|a| a.mono_ns).min()?;
        if count < 8 || latest.mono_ns - oldest < 120 * NS as u64 {
            return None;
        }
        // Fit UTC-minus-monotonic vs elapsed milliseconds. Center the
        // observations around the latest sample before computing sums.
        let (mut x, mut y, mut xy, mut xx) = (0i128, 0i128, 0i128, 0i128);
        for point in self.samples.iter().flatten() {
            let elapsed = (latest.mono_ns - point.mono_ns) as i64;
            let dx = i128::from(-elapsed / 1_000_000);
            let dy = i128::from(point.utc_ns - latest.utc_ns + elapsed);
            x += dx;
            y += dy;
            xy += dx * dy;
            xx += dx * dx;
        }
        let n = count as i128;
        let result = ((n * xy - x * y) * 1_000).checked_div(n * xx - x * x)?;
        (result.abs() <= i128::from(MAX_RATE_PPB)).then_some(result as i64)
    }
}

/// Consecutive calendar rollovers matched to captured SQW edges.
#[derive(Default)]
pub struct RtcSqw {
    anchor: Option<Anchor>,
    consecutive: u8,
}

impl RtcSqw {
    pub const fn new() -> Self {
        Self { anchor: None, consecutive: 0 }
    }

    pub fn observe(&mut self, anchor: Anchor, ntp_utc: Option<i64>) {
        let continuous = self.anchor.is_some_and(|last| {
            anchor.utc_ns.abs_diff(last.utc_ns + NS) <= 5_000_000
                && (995_000_000..=1_005_000_000)
                    .contains(&anchor.mono_ns.saturating_sub(last.mono_ns))
        });
        self.consecutive = match ntp_utc {
            Some(utc) if utc.abs_diff(anchor.utc_ns) <= 150_000_000 => {
                if continuous { self.consecutive.saturating_add(1) } else { 1 }
            }
            None if continuous && self.consecutive >= 3 => self.consecutive,
            _ => 0,
        };
        self.anchor = Some(anchor);
    }

    /// Each hardware report represents another 32,768 oscillator cycles.
    pub fn observe_32k(&mut self, at: u64, ntp: Option<i64>, calendar: Option<i64>) {
        let utc = ntp.or_else(|| self.anchor.map(|last| last.utc_ns + NS));
        if let Some((utc_ns, calendar)) = utc.zip(calendar) {
            if calendar.abs_diff(utc_ns) <= 150_000_000 {
                self.observe(Anchor { mono_ns: at, utc_ns }, ntp);
                if self.consecutive != 0 {
                    return;
                }
            }
        }
        *self = Self::new();
    }

    pub fn at(&self, now: u64) -> Option<i64> {
        let anchor = self.anchor?;
        (self.consecutive >= 3 && now.saturating_sub(anchor.mono_ns) < 1_500_000_000)
            .then(|| anchor.at(now))
            .flatten()
    }
}

#[derive(Default)]
pub struct Clock {
    pub ntp: Option<Model>,
    pub rtc: Option<Anchor>,
    pub rtc_sqw: RtcSqw,
    pub rtc_32k: RtcSqw,
}

impl Clock {
    pub fn ntp_at(&self, now: u64) -> Option<i64> {
        self.ntp
            .filter(|a| now.saturating_sub(a.last_valid_ns) < NTP_FRESH_NS)?
            .at(now)
    }

    pub fn select(&self, now: u64) -> (Source, Option<i64>) {
        self.select_input(now, crate::wwvb_settings::RtcInput::Sqw)
    }

    pub fn select_input(&self, now: u64, input: crate::wwvb_settings::RtcInput) -> (Source, Option<i64>) {
        if let Some(utc) = self.ntp_at(now) {
            return (Source::Ntp, Some(utc));
        }
        if self.ntp.is_some_and(|a| now.saturating_sub(a.last_valid_ns) < HOLDOVER_NS) {
            let reference = match input {
                crate::wwvb_settings::RtcInput::Sqw => &self.rtc_sqw,
                crate::wwvb_settings::RtcInput::Clock32k => &self.rtc_32k,
            };
            if let Some(utc) = reference.at(now) {
                return (Source::Holdover, Some(utc));
            }
        }
        if let Some(utc) = self.rtc
            .filter(|a| now.saturating_sub(a.mono_ns) < 2 * NS as u64)
            .and_then(|a| a.at(now))
        {
            return (Source::RtcOnly, Some(utc));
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
    (MIN_UTC..MAX_UTC)
        .contains(&utc)
        .then_some(utc * NS + ((fraction * NS as u64) >> 32) as i64)
}

pub fn reply(packet: &[u8], cookie: [u8; 8], rtt_ns: u64) -> Option<(i64, u64)> {
    if packet.len() < 48
        || packet[0] >> 6 == 3
        || !matches!((packet[0] >> 3) & 7, 3 | 4)
        || packet[0] & 7 != 4
        || !(1..=15).contains(&packet[1])
        || packet[24..32] != cookie
        || rtt_ns > 250_000_000
    {
        return None;
    }
    let received = timestamp(&packet[32..40])?;
    let transmitted = timestamp(&packet[40..48])?;
    let processing: u64 = transmitted.checked_sub(received)?.try_into().ok()?;
    let network = rtt_ns.checked_sub(processing)?;
    Some((transmitted + (network / 2) as i64, network))
}
