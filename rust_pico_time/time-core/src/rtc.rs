use crate::{civil, epoch};

#[derive(Clone, Copy)]
pub enum CalendarWrite {
    Pps { after_ns: u64, epoch: i64 },
    Coarse { epoch: i64 },
}

pub const PPS_CALENDAR_WRITE_WINDOW_NS: u64 = 25_000_000;
fn unbcd(b: u8) -> Option<u8> {
    if b & 15 > 9 || b >> 4 > 9 {
        None
    } else {
        Some((b >> 4) * 10 + (b & 15))
    }
}
fn bcd(b: u8) -> u8 {
    ((b / 10) << 4) | (b % 10)
}

pub fn decode(p: &[u8; 7]) -> Option<i64> {
    if p[5] & 0x80 != 0 {
        return None;
    } // DS3231 century bit: 2100 is outside this build's range
    let hour = if p[2] & 0x40 != 0 {
        let h = unbcd(p[2] & 0x1f)?;
        if !(1..=12).contains(&h) {
            return None;
        }
        h % 12 + if p[2] & 0x20 != 0 { 12 } else { 0 }
    } else {
        unbcd(p[2] & 0x3f)?
    };
    epoch(
        2000 + unbcd(p[6])? as u16,
        unbcd(p[5] & 0x1f)?,
        unbcd(p[4] & 0x3f)?,
        hour,
        unbcd(p[1] & 0x7f)?,
        unbcd(p[0] & 0x7f)?,
    )
}

pub fn encode(seconds: i64) -> Option<[u8; 8]> {
    let (y, m, d, h, min, s) = civil(seconds);
    if !(2000..=2099).contains(&y) {
        return None;
    }
    Some([
        0,
        bcd(s),
        bcd(min),
        bcd(h),
        1,
        bcd(d),
        bcd(m),
        bcd((y - 2000) as u8),
    ])
}

/// Same rate estimator and loss policy as rtc_32k.c; timestamps include its
/// conservative 100 us report-endpoint latency budget, not PIO capture precision.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Rate32k {
    pub enabled: bool,
    pub valid: bool,
    pub last_ns: u64,
    pub base_ns: u64,
    pub sequence: u32,
    pub base_sequence: u32,
    pub samples: u32,
    pub rejects: u32,
    pub good_blocks: u32,
    pub frequency_error_ppm: f64,
    pub uncertainty_ppm: f64,
    pub pico_period_ns: f64,
    pub last_reject: u32,
}
impl Rate32k {
    pub const fn new() -> Self {
        Self {
            enabled: true,
            valid: false,
            last_ns: 0,
            base_ns: 0,
            sequence: 0,
            base_sequence: 0,
            samples: 0,
            rejects: 0,
            good_blocks: 0,
            frequency_error_ppm: 0.,
            uncertainty_ppm: 0.,
            pico_period_ns: 0.,
            last_reject: 0,
        }
    }
    pub fn observe(&mut self, t: u64, seq: u32, locked: bool, pps_period: u32) {
        self.enabled = true;
        let interval = t.saturating_sub(self.last_ns);
        let contiguous = self.last_ns != 0
            && t > self.last_ns
            && seq.wrapping_sub(self.sequence) == 1
            && (995_000_000..=1_005_000_000).contains(&interval);
        if !contiguous {
            self.valid = false;
            self.base_ns = 0;
            self.good_blocks = 0;
            if self.last_ns != 0 {
                self.rejects = self.rejects.saturating_add(1);
                self.last_reject = 1;
            }
        } else {
            self.pico_period_ns = if self.pico_period_ns > 0. {
                self.pico_period_ns + (interval as f64 - self.pico_period_ns) / 16.
            } else {
                interval as f64
            };
        }
        self.last_ns = t;
        self.sequence = seq;
        if !locked {
            self.base_ns = 0;
            return;
        }
        if self.base_ns == 0 {
            self.base_ns = t;
            self.base_sequence = seq;
            return;
        }
        let reports = seq.wrapping_sub(self.base_sequence);
        if reports < 64 {
            return;
        }
        let ppm = if reports <= 128 {
            crate::timing::frequency_32k(t - self.base_ns, reports * 32768, pps_period)
        } else {
            None
        };
        if let Some(ppm) =
            ppm.filter(|v| !self.valid || (*v - self.frequency_error_ppm).abs() <= 5.)
        {
            let residual = if self.good_blocks > 0 {
                (ppm - self.frequency_error_ppm).abs()
            } else {
                1.
            };
            self.frequency_error_ppm = if self.good_blocks > 0 {
                self.frequency_error_ppm + (ppm - self.frequency_error_ppm) / 8.
            } else {
                ppm
            };
            self.uncertainty_ppm = 1.6 + residual;
            self.samples = self.samples.saturating_add(1);
            self.good_blocks = (self.good_blocks + 1).min(4);
            self.valid = self.good_blocks >= 4;
            self.last_reject = 0;
        } else {
            self.rejects = self.rejects.saturating_add(1);
            self.last_reject = 2;
            self.valid = false;
            self.good_blocks = 0;
        }
        self.base_ns = t;
        self.base_sequence = seq;
    }
}
#[derive(Clone, Copy)]
pub struct Signal32k {
    pub rate: Rate32k,
    pub reports: u64,
    pub frequency_hz: f64,
}
impl core::ops::Deref for Signal32k {
    type Target = Rate32k;
    fn deref(&self) -> &Rate32k {
        &self.rate
    }
}
impl Default for Signal32k {
    fn default() -> Self {
        Self::new()
    }
}
impl Signal32k {
    pub const fn new() -> Self {
        Self {
            rate: Rate32k::new(),
            reports: 0,
            frequency_hz: 0.,
        }
    }
    pub fn reset(&mut self) {
        let enabled = self.rate.enabled;
        *self = Self::new();
        self.rate.enabled = enabled;
    }
    pub fn report(&mut self, seq: u32, now: u64, locked: bool, scale: f64) {
        self.report_period(seq, now, locked, (1e9 / (1. + scale / 1e9)) as u32);
    }
    pub fn report_period(&mut self, seq: u32, now: u64, locked: bool, period: u32) {
        self.rate.observe(now, seq, locked, period);
        self.reports += 1;
        self.frequency_hz = if self.rate.samples > 0 {
            32768. * (1. + self.rate.frequency_error_ppm / 1e6)
        } else {
            0.
        };
    }
    pub fn present(&self, now: u64) -> bool {
        self.reports > 0 && crate::timing::edge_fresh(now, self.rate.last_ns, 2_500_000_000)
    }
    pub fn qualified(&self, now: u64) -> bool {
        self.rate.valid && self.present(now)
    }
}
