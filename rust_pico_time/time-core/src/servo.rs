//! Integer alpha-beta PPS discipline and robust statistics from main.c.
//! Signed shifts deliberately round negative corrections down, as on RP2350 C.
pub const ALPHA_SHIFT: u32 = 3;
pub const BETA_SHIFT: u32 = 6;
pub const MIN_PERIOD: u64 = 995_000_000;
pub const MAX_PERIOD: u64 = 1_005_000_000;
pub const MAX_MEDIAN_WINDOW: usize = 32;
const DEFAULT_MEDIAN_WINDOW: usize = 5;
const DEFAULT_OUTLIER_FLOOR_NS: u64 = 50_000;
const JITTER: usize = 60;

#[derive(Clone, Copy, Debug)]
pub struct Accuracy {
    pub active: bool,
    pub rms_us: u32,
    pub filter_shift: u8,
}
impl Accuracy {
    pub const fn inactive() -> Self {
        Self {
            active: false,
            rms_us: 0,
            filter_shift: 7,
        }
    }
}

fn median(mut values: [u64; MAX_MEDIAN_WINDOW], count: usize) -> u64 {
    values[..count].sort_unstable();
    if count == 0 {
        0
    } else {
        values[count / 2]
    }
}

#[derive(Clone, Copy)]
pub struct Servo {
    pub valid: bool,
    pub period_ns: u64,
    pub rate_ns_per_sec: i64,
    pub innovation_ns: i64,
    pub rejected: u32,
    history: [u64; MAX_MEDIAN_WINDOW],
    history_count: usize,
    history_index: usize,
    median_window: usize,
    outlier_floor_ns: u64,
    pub jitter_count: u32,
    jitter_index: usize,
    jitter: [i64; JITTER],
    jitter_sumsq: u64,
    pub jitter_last_ns: i64,
    pub period_error_ns: i64,
    alpha_remainder: i64,
    beta_remainder: i64,
    alpha_shift: u32,
    beta_shift: u32,
    suspect_period_ns: u64,
    suspect_count: u8,
}
impl Default for Servo {
    fn default() -> Self {
        Self::new()
    }
}
impl Servo {
    pub const fn new() -> Self {
        Self {
            valid: false,
            period_ns: 1_000_000_000,
            rate_ns_per_sec: 0,
            innovation_ns: 0,
            rejected: 0,
            history: [0; MAX_MEDIAN_WINDOW],
            history_count: 0,
            history_index: 0,
            median_window: DEFAULT_MEDIAN_WINDOW,
            outlier_floor_ns: DEFAULT_OUTLIER_FLOOR_NS,
            jitter_count: 0,
            jitter_index: 0,
            jitter: [0; JITTER],
            jitter_sumsq: 0,
            jitter_last_ns: 0,
            period_error_ns: 0,
            alpha_remainder: 0,
            beta_remainder: 0,
            alpha_shift: ALPHA_SHIFT,
            beta_shift: BETA_SHIFT,
            suspect_period_ns: 0,
            suspect_count: 0,
        }
    }
    /// Capture recovery clears sample history but retains learned period/rate,
    /// matching the deployed C recovery path.
    pub fn recover(&mut self) {
        let (valid, period, rate) = (self.valid, self.period_ns, self.rate_ns_per_sec);
        let (alpha_shift, beta_shift) = self.gains();
        let (window, floor) = (self.median_window, self.outlier_floor_ns);
        *self = Self::new();
        self.set_gains(alpha_shift, beta_shift);
        self.set_interval_filter(window, floor);
        self.valid = valid;
        self.period_ns = period;
        self.rate_ns_per_sec = rate;
    }
    pub fn set_gains(&mut self, alpha_shift: u32, beta_shift: u32) {
        assert!((1..=15).contains(&alpha_shift) && (1..=15).contains(&beta_shift));
        self.alpha_shift = alpha_shift;
        self.beta_shift = beta_shift;
        self.alpha_remainder = 0;
        self.beta_remainder = 0;
    }
    pub fn gains(&self) -> (u32, u32) {
        (self.alpha_shift, self.beta_shift)
    }
    pub fn set_interval_filter(&mut self, median_window: usize, outlier_floor_ns: u64) {
        assert!((1..=MAX_MEDIAN_WINDOW).contains(&median_window));
        self.median_window = median_window;
        self.outlier_floor_ns = outlier_floor_ns;
        self.history_count = 0;
        self.history_index = 0;
        self.suspect_count = 0;
    }
    pub(crate) fn discard_rate_candidate(&mut self) {
        self.suspect_count = 0;
    }
    pub fn median_ns(&self) -> u64 {
        median(self.history, self.history_count)
    }
    pub fn mad_ns(&self) -> u64 {
        if self.history_count < 3 {
            return 0;
        }
        let center = self.median_ns();
        let mut deviations = [0; MAX_MEDIAN_WINDOW];
        for (d, sample) in deviations.iter_mut().zip(&self.history[..self.history_count]) {
            *d = sample.abs_diff(center);
        }
        median(deviations, self.history_count)
    }
    pub fn threshold_ns(&self) -> u64 {
        if self.history_count < 3 {
            u64::MAX
        } else {
            self.mad_ns().saturating_mul(6).max(self.outlier_floor_ns)
        }
    }
    pub fn jitter_rms_ns(&self) -> u64 {
        if self.jitter_count == 0 {
            0
        } else {
            libm::ceil(libm::sqrt(
                self.jitter_sumsq as f64 / self.jitter_count as f64,
            )) as u64
        }
    }
    pub fn jitter_range_ns(&self) -> (i64, i64) {
        let values = &self.jitter[..self.jitter_count as usize];
        (
            *values.iter().min().unwrap_or(&0),
            *values.iter().max().unwrap_or(&0),
        )
    }
    pub fn frequency_ppb(&self) -> f64 {
        (1_000_000_000. / self.period_ns as f64 - 1.) * 1e9
    }
    pub fn accuracy(&self, pps_time_valid: bool) -> Accuracy {
        if !pps_time_valid || !self.valid || self.jitter_count < 30 {
            return Accuracy::inactive();
        }
        let sum: u64 = self.jitter[..self.jitter_count as usize]
            .iter()
            .map(|ns| (ns / 1000).unsigned_abs().pow(2))
            .sum();
        let rms = libm::sqrt(sum as f64 / self.jitter_count as f64);
        Accuracy {
            active: rms <= 3000. && (self.jitter_last_ns / 1000).abs() <= 8000,
            rms_us: (rms + 0.5) as u32,
            filter_shift: if rms <= 200. {
                10
            } else if rms <= 500. {
                9
            } else if rms <= 1500. {
                8
            } else {
                7
            },
        }
    }
    pub fn update(&mut self, measured: u64) -> bool {
        self.update_inner(measured, false)
    }
    pub(crate) fn update_fractional(&mut self, measured: u64) -> bool {
        self.update_inner(measured, true)
    }
    fn update_inner(&mut self, measured: u64, fractional: bool) -> bool {
        if !self.record_interval(measured, fractional) {
            return false;
        }
        if !self.valid {
            self.period_ns = measured;
            self.rate_ns_per_sec = 0;
            self.innovation_ns = 0;
            self.valid = true;
            return true;
        }
        let prediction = self.period_ns as i64 + self.rate_ns_per_sec;
        let (alpha, beta) = if fractional {
            // Preserve small persistent corrections without changing the gains.
            let alpha = self.innovation_ns + self.alpha_remainder;
            let beta = self.innovation_ns + self.beta_remainder;
            self.alpha_remainder = alpha % (1 << self.alpha_shift);
            self.beta_remainder = beta % (1 << self.beta_shift);
            (
                alpha / (1 << self.alpha_shift),
                beta / (1 << self.beta_shift),
            )
        } else {
            (
                self.innovation_ns >> self.alpha_shift,
                self.innovation_ns >> self.beta_shift,
            )
        };
        self.period_ns = (prediction + alpha) as u64;
        self.rate_ns_per_sec = (self.rate_ns_per_sec + beta).clamp(-200_000, 200_000);
        self.period_ns = self.period_ns.clamp(MIN_PERIOD, MAX_PERIOD);
        true
    }

    fn record_interval(&mut self, measured: u64, recover_rate: bool) -> bool {
        if !(MIN_PERIOD..=MAX_PERIOD).contains(&measured) {
            self.suspect_count = 0;
            return false;
        }
        // C records jitter before MAD rejection: a rejected physical interval
        // must still increase the advertised error envelope.
        let center = if self.history_count > 0 {
            self.median_ns()
        } else {
            1_000_000_000
        };
        self.period_error_ns = measured as i64 - 1_000_000_000;
        self.jitter_last_ns = measured as i64 - center as i64;
        if self.jitter_count == JITTER as u32 {
            self.jitter_sumsq -= self.jitter[self.jitter_index].unsigned_abs().pow(2);
        }
        self.jitter[self.jitter_index] = self.jitter_last_ns;
        self.jitter_sumsq += self.jitter_last_ns.unsigned_abs().pow(2);
        self.jitter_index = (self.jitter_index + 1) % JITTER;
        self.jitter_count = (self.jitter_count + 1).min(JITTER as u32);
        let prediction = self.period_ns as i64 + self.rate_ns_per_sec;
        self.innovation_ns = measured as i64 - prediction;
        if self.history_count >= 3 && measured.abs_diff(center) > self.threshold_ns() {
            if !recover_rate {
                self.rejected = self.rejected.saturating_add(1);
                return false;
            }
            if self.suspect_count != 0 && self.suspect_period_ns.abs_diff(measured) <= 1_000 {
                self.suspect_count += 1;
            } else {
                self.suspect_period_ns = measured;
                self.suspect_count = 1;
            }
            if self.suspect_count < 3 {
                self.rejected = self.rejected.saturating_add(1);
                return false;
            }
            // Start a clean baseline. PPS still has to pass normal UTC
            // association and recovery before it can be published.
            let rejected = self.rejected;
            self.recover();
            self.rejected = rejected;
            self.valid = false;
        }
        self.suspect_count = 0;
        self.history[self.history_index] = measured;
        self.history_index = (self.history_index + 1) % self.median_window;
        self.history_count = (self.history_count + 1).min(self.median_window);
        true
    }
}
