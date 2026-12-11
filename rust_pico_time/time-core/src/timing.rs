//! Native Rust port of rtc_holdover.c. repr(C) permits host-only differential
//! tests against the original implementation; the firmware links no C code.
use crate::NS;

pub const PHASE_WINDOW: usize = 9;
pub use crate::aging::{SLOPE_INTERVAL_NS, SLOPE_WINDOW};
pub const MAX_ERROR_NS: u64 = 100_000_000;
pub const HOLDOVER_MARGIN_NS: u64 = 2_000_000;
pub const HOLDOVER_MAX_SECONDS: u64 = 86400;

#[repr(i32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Quality {
    #[default]
    None = 0,
    Pps = 1,
    RtcSqw = 2,
    CoarseGps = 3,
    CoarseRtc = 4,
}
impl Quality {
    pub fn stratum(self) -> u8 {
        match self {
            Self::Pps => 1,
            Self::RtcSqw => 2,
            _ => 16,
        }
    }
    pub fn refid(self) -> &'static [u8; 4] {
        match self {
            Self::Pps => b"GPS ",
            Self::RtcSqw => b"RTC ",
            _ => b"LOCL",
        }
    }
    pub fn is_rtc(self) -> bool {
        matches!(self, Self::RtcSqw | Self::CoarseRtc)
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "NONE",
            Self::Pps => "PPS",
            Self::RtcSqw => "RTC_SQW",
            Self::CoarseGps => "GPS_COARSE",
            Self::CoarseRtc => "RTC_COARSE",
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PhaseFilter {
    pub samples_ns: [i64; PHASE_WINDOW],
    pub count: u32,
    pub index: u32,
    pub sample_count: u32,
    pub reject_count: u32,
    pub qualifying_samples: u32,
    pub offset_ns: i64,
    pub jitter_ns: u64,
    pub qualified: bool,
}
fn median(v: &mut [i64]) -> i64 {
    v.sort_unstable();
    v[v.len() / 2]
}
impl PhaseFilter {
    pub const fn new() -> Self {
        Self {
            samples_ns: [0; PHASE_WINDOW],
            count: 0,
            index: 0,
            sample_count: 0,
            reject_count: 0,
            qualifying_samples: 0,
            offset_ns: 0,
            jitter_ns: 0,
            qualified: false,
        }
    }
    pub fn observe(&mut self, phase_ns: i64) -> bool {
        if !(-450_000_000..=450_000_000).contains(&phase_ns) {
            self.qualifying_samples = 0;
            self.reject_count = self.reject_count.saturating_add(1);
            return false;
        }
        let n = self.count as usize;
        let mut copy = self.samples_ns;
        let center = if n > 0 {
            median(&mut copy[..n])
        } else {
            phase_ns
        };
        for (v, &sample) in copy.iter_mut().zip(&self.samples_ns).take(n) {
            *v = (sample - center).abs();
        }
        let mad = if n > 0 {
            median(&mut copy[..n]) as u64
        } else {
            0
        };
        let threshold = (mad * 6).max(2_000_000);
        if n >= 5 && (phase_ns - center).unsigned_abs() > threshold {
            self.qualifying_samples = 0;
            self.reject_count = self.reject_count.saturating_add(1);
            return false;
        }
        self.samples_ns[self.index as usize] = phase_ns;
        self.index = (self.index + 1) % PHASE_WINDOW as u32;
        self.count = (self.count + 1).min(PHASE_WINDOW as u32);
        self.sample_count = self.sample_count.saturating_add(1);
        self.qualifying_samples = self.qualifying_samples.saturating_add(1);
        copy = self.samples_ns;
        self.offset_ns = median(&mut copy[..self.count as usize]);
        self.jitter_ns = self.samples_ns[..self.count as usize]
            .iter()
            .map(|&v| (v - self.offset_ns).unsigned_abs())
            .max()
            .unwrap_or(0);
        self.qualified =
            (self.qualified || self.qualifying_samples >= 32) && self.jitter_ns <= 1_000_000;
        true
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FrequencyFilter {
    pub time_ns: [u64; SLOPE_WINDOW],
    pub phase_ns: [i64; SLOPE_WINDOW],
    pub count: u32,
    pub index: u32,
    pub last_ns: u64,
    pub duration_ns: u64,
    pub frequency_error_ppm: f64,
    pub uncertainty_ppm: f64,
    pub valid: bool,
}
impl Default for FrequencyFilter {
    fn default() -> Self {
        Self::new()
    }
}
impl FrequencyFilter {
    pub const fn new() -> Self {
        Self {
            time_ns: [0; SLOPE_WINDOW],
            phase_ns: [0; SLOPE_WINDOW],
            count: 0,
            index: 0,
            last_ns: 0,
            duration_ns: 0,
            frequency_error_ppm: 0.,
            uncertainty_ppm: 0.,
            valid: false,
        }
    }
    pub fn observe(&mut self, now_ns: u64, phase_ns: i64) -> bool {
        self.observe_at_interval(now_ns, phase_ns, SLOPE_INTERVAL_NS)
    }
    pub fn observe_at_interval(&mut self, now_ns: u64, phase_ns: i64, interval_ns: u64) -> bool {
        if self.count > 0 && (now_ns <= self.last_ns || now_ns - self.last_ns < interval_ns) {
            return false;
        }
        self.time_ns[self.index as usize] = now_ns;
        self.phase_ns[self.index as usize] = phase_ns;
        self.last_ns = now_ns;
        self.index = (self.index + 1) % SLOPE_WINDOW as u32;
        self.count = (self.count + 1).min(SLOPE_WINDOW as u32);
        if self.count < 6 {
            return true;
        }
        let base = self.time_ns[if self.count == SLOPE_WINDOW as u32 {
            self.index as usize
        } else {
            0
        }];
        let (mut sx, mut sy, mut sxx, mut sxy) = (0., 0., 0., 0.);
        for i in 0..self.count as usize {
            let x = (self.time_ns[i] - base) as f64 / 1e9;
            let y = self.phase_ns[i] as f64 / 1000.;
            sx += x;
            sy += y;
            sxx += x * x;
            sxy += x * y;
        }
        let n = self.count as f64;
        let xx = sxx - sx * sx / n;
        if xx <= 0. {
            return true;
        }
        let slope = (sxy - sx * sy / n) / xx;
        let intercept = (sy - slope * sx) / n;
        let mut rss = 0.;
        for i in 0..self.count as usize {
            let x = (self.time_ns[i] - base) as f64 / 1e9;
            let residual = self.phase_ns[i] as f64 / 1000. - intercept - slope * x;
            rss += residual * residual;
        }
        self.frequency_error_ppm = -slope;
        self.uncertainty_ppm = 3. * libm::sqrt(rss / (n - 2.) / xx) + 0.01;
        self.duration_ns = now_ns - base;
        self.valid = self.uncertainty_ppm.is_finite() && self.frequency_error_ppm.abs() <= 100.;
        true
    }
}

pub fn aging_delta(fast_ppm: f64, sensitivity: f64, max_step: u32, current: i8) -> i32 {
    if !fast_ppm.is_finite() || !sensitivity.is_finite() || sensitivity <= 0. {
        return 0;
    }
    libm::round(fast_ppm / sensitivity)
        .clamp(-(max_step as f64), max_step as f64)
        .clamp(
            (-128 - current as i32) as f64,
            (127 - current as i32) as f64,
        ) as i32
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Holdover {
    pub active: bool,
    pub start_ns: u64,
    pub initial_error_ns: u64,
    pub frequency_uncertainty_ppm: f64,
}
#[derive(Clone, Copy, Debug)]
pub struct HoldoverPolicy {
    pub max_seconds: u64,
    pub max_error_ns: u64,
    pub margin_ns: u64,
}
impl HoldoverPolicy {
    pub const DEFAULT: Self = Self {
        max_seconds: HOLDOVER_MAX_SECONDS,
        max_error_ns: MAX_ERROR_NS,
        margin_ns: HOLDOVER_MARGIN_NS,
    };
}
impl Holdover {
    pub fn error_ns(&self, now: u64) -> u64 {
        self.error_with_margin(now, HOLDOVER_MARGIN_NS)
    }
    pub fn error_with_margin(&self, now: u64, margin_ns: u64) -> u64 {
        if !self.frequency_uncertainty_ppm.is_finite() || self.frequency_uncertainty_ppm < 0. {
            return u64::MAX;
        }
        let age = if self.active {
            now.saturating_sub(self.start_ns)
        } else {
            0
        };
        let total = self.initial_error_ns as f64
            + margin_ns as f64
            + age as f64 * self.frequency_uncertainty_ppm / 1e6;
        if !total.is_finite() || total < 0. || total >= u64::MAX as f64 {
            u64::MAX
        } else {
            libm::ceil(total) as u64
        }
    }
    pub fn within_policy(&self, now: u64) -> bool {
        self.within_limits(now, HoldoverPolicy::DEFAULT)
    }
    fn within_limits(&self, now: u64, policy: HoldoverPolicy) -> bool {
        self.active
            && now >= self.start_ns
            && (now - self.start_ns) / (NS as u64) < policy.max_seconds
            && self.error_with_margin(now, policy.margin_ns) <= policy.max_error_ns
    }
}

pub fn frequency_32k(elapsed: u64, cycles: u32, pps_period: u32) -> Option<f64> {
    if elapsed == 0 || cycles == 0 || pps_period == 0 {
        return None;
    }
    let ppm = (cycles as f64 * pps_period as f64 / (elapsed as f64 * 32768.) - 1.) * 1e6;
    (ppm.is_finite() && ppm.abs() <= 100.).then_some(ppm)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Recovery {
    pub last_edge_ns: u64,
    pub good_pulses: u32,
    pub locked: bool,
}
impl Recovery {
    pub const DEFAULT_GOOD_PULSES: u32 = 4;

    pub fn observe(&mut self, edge: u64, accepted: bool) -> bool {
        self.observe_with_required(edge, accepted, Self::DEFAULT_GOOD_PULSES)
    }

    pub fn observe_with_required(&mut self, edge: u64, accepted: bool, required: u32) -> bool {
        let required = required.max(1);
        let contiguous = self.last_edge_ns > 0
            && edge > self.last_edge_ns
            && (995_000_000..=1_005_000_000).contains(&(edge - self.last_edge_ns));
        if !accepted {
            self.good_pulses = 0;
            self.locked = false;
        } else {
            self.good_pulses = if contiguous {
                self.good_pulses.saturating_add(1).min(required)
            } else {
                1
            };
            self.locked = self.good_pulses >= required;
        }
        self.last_edge_ns = edge;
        self.locked
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Continuity {
    pub initialized: bool,
    pub counter_ns: u64,
    pub utc_ns: i64,
    pub residual_ns: i64,
    pub rate: f64,
}
impl Continuity {
    pub fn update(&mut self, counter: u64, target: i64) -> i64 {
        if !self.initialized {
            self.initialized = true;
            self.counter_ns = counter;
            self.utc_ns = target;
            self.residual_ns = 0;
            self.rate = 1.;
            return target;
        }
        if counter <= self.counter_ns {
            return self.utc_ns - ((self.counter_ns - counter) as f64 * self.rate) as i64;
        }
        let elapsed = counter - self.counter_ns;
        let predicted = self.utc_ns + elapsed as i64;
        let error = target - predicted;
        let limit = (elapsed / 1_000_000 * 500 + (elapsed % 1_000_000) * 500 / 1_000_000) as i64;
        let correction = error.clamp(-limit, limit);
        self.utc_ns = predicted + correction;
        self.rate = 1. + correction as f64 / elapsed as f64;
        self.counter_ns = counter;
        self.residual_ns = error - correction;
        self.utc_ns
    }
}

pub fn status_output_bits(status: u8, enable_32k: bool) -> u8 {
    (status & 4) | 0x83 | if enable_32k { 8 } else { 0 }
}
pub fn edge_fresh(now: u64, edge: u64, timeout: u64) -> bool {
    edge != 0 && now >= edge && now - edge < timeout
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct SelectedTime {
    pub valid: bool,
    pub unix_sec: i64,
    pub fraction: u32,
    pub quality: Quality,
}
impl SelectedTime {
    pub fn ns(self) -> Option<i64> {
        self.valid
            .then_some(self.unix_sec * NS + ((self.fraction as u64 * NS as u64) >> 32) as i64)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Observation {
    pub now_ns: u64,
    pub pps_ns: u64,
    pub pps_timeout_ns: u64,
    pub pps_epoch_s: i64,
    pub pps_period_ns: u32,
    pub rtc_valid: bool,
    pub rtc_edge_ns: u64,
    pub rtc_timeout_ns: u64,
    pub rtc_qualified_ns: u64,
    pub rtc_epoch_s: i64,
    pub rtc_phase_ns: i64,
    pub rtc_period_ns: u32,
    pub rtc_jitter_ns: u64,
    pub rtc_reference_error_ns: u64,
    pub rtc_fast_ppm: f64,
    pub rtc_uncertainty_ppm: f64,
    pub coarse_valid: bool,
    pub coarse_rtc: bool,
    pub coarse_epoch_s: i64,
}

pub fn select(o: &Observation, h: &mut Holdover, c: &mut Continuity) -> SelectedTime {
    select_with_policy(o, h, c, HoldoverPolicy::DEFAULT)
}

pub fn select_with_policy(
    o: &Observation,
    h: &mut Holdover,
    c: &mut Continuity,
    policy: HoldoverPolicy,
) -> SelectedTime {
    let mut out = SelectedTime::default();
    let mut target = 0;
    if edge_fresh(o.now_ns, o.pps_ns, o.pps_timeout_ns) && o.pps_period_ns > 0 {
        let elapsed = ((o.now_ns - o.pps_ns) as f64 * 1e9 / o.pps_period_ns as f64) as i64;
        target = o.pps_epoch_s * NS + elapsed;
        out.valid = true;
        out.quality = Quality::Pps;
        h.active = false;
    } else if o.rtc_valid
        && o.rtc_period_ns > 0
        && edge_fresh(o.now_ns, o.rtc_edge_ns, o.rtc_timeout_ns)
    {
        if !h.active {
            h.active = true;
            h.start_ns = o.rtc_qualified_ns;
            h.initial_error_ns = o.rtc_jitter_ns.saturating_add(o.rtc_reference_error_ns);
            h.frequency_uncertainty_ppm = o.rtc_uncertainty_ppm;
        }
        let mut elapsed = ((o.now_ns - o.rtc_edge_ns) as f64 * 1e9 / o.rtc_period_ns as f64) as i64
            + o.rtc_phase_ns;
        elapsed -= (o.now_ns.saturating_sub(h.start_ns) as f64 * o.rtc_fast_ppm / 1e6) as i64;
        target = o.rtc_epoch_s * NS + elapsed;
        out.valid = true;
        out.quality = if h.within_limits(o.now_ns, policy) {
            Quality::RtcSqw
        } else {
            Quality::CoarseRtc
        };
    } else if o.coarse_valid {
        target = o.coarse_epoch_s * NS;
        out.valid = true;
        out.quality = if o.coarse_rtc {
            Quality::CoarseRtc
        } else {
            Quality::CoarseGps
        };
    }
    if out.valid {
        if c.initialized || matches!(out.quality, Quality::Pps | Quality::RtcSqw) {
            target = c.update(o.now_ns, target);
            let residual = c.residual_ns.unsigned_abs();
            let (reference, limit) = if out.quality == Quality::RtcSqw {
                (
                    h.error_with_margin(o.now_ns, policy.margin_ns),
                    policy.max_error_ns,
                )
            } else {
                (0, MAX_ERROR_NS)
            };
            if residual > limit || reference > limit.saturating_sub(residual) {
                out.quality = if matches!(out.quality, Quality::Pps | Quality::CoarseGps) {
                    Quality::CoarseGps
                } else {
                    Quality::CoarseRtc
                };
            }
        }
        out.unix_sec = target.div_euclid(NS);
        out.fraction = (((target.rem_euclid(NS) as u64) << 32) / NS as u64) as u32;
    }
    out
}
