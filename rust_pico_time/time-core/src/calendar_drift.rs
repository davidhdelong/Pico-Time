//! C's whole-calendar regression diagnostic; never used to discipline UTC.
#[derive(Clone, Copy)]
pub struct Estimator {
    valid: bool,
    base_epoch: i64,
    sum_x: f64,
    sum_y: f64,
    sum_xx: f64,
    sum_xy: f64,
    samples: u32,
}
impl Default for Estimator {
    fn default() -> Self {
        Self::new()
    }
}
impl Estimator {
    pub const fn new() -> Self {
        Self {
            valid: false,
            base_epoch: 0,
            sum_x: 0.,
            sum_y: 0.,
            sum_xx: 0.,
            sum_xy: 0.,
            samples: 0,
        }
    }
    pub fn observe(&mut self, epoch: i64, sample_us: f64) {
        if !sample_us.is_finite() {
            return;
        }
        if !self.valid {
            self.valid = true;
            self.base_epoch = epoch;
        }
        let Some(elapsed) = epoch.checked_sub(self.base_epoch) else {
            return;
        };
        let x = elapsed as f64;
        self.sum_x += x;
        self.sum_y += sample_us;
        self.sum_xx += x * x;
        self.sum_xy += x * sample_us;
        self.samples = self.samples.saturating_add(1);
    }
    pub fn slope_us_per_sec(&self) -> Option<f64> {
        if !self.valid || self.samples < 2 {
            return None;
        }
        let n = self.samples as f64;
        let denominator = n * self.sum_xx - self.sum_x * self.sum_x;
        if denominator <= 0. {
            return None;
        }
        let slope = (n * self.sum_xy - self.sum_x * self.sum_y) / denominator;
        slope.is_finite().then_some(slope)
    }
    pub fn us_per_day_x10(&self) -> i32 {
        self.slope_us_per_sec()
            .map_or(0, |slope| (slope * 864_000.) as i32)
    }
}

#[derive(Clone, Copy)]
pub struct CalendarDrift {
    pub estimator: Estimator,
    next_ns: u64,
}
impl Default for CalendarDrift {
    fn default() -> Self {
        Self::new()
    }
}
impl CalendarDrift {
    pub const fn new() -> Self {
        Self {
            estimator: Estimator::new(),
            next_ns: 0,
        }
    }
    /// Match C's 1 h interval for <=1 second calendar disagreement, otherwise
    /// 10 min. A >=5 second disagreement needs a write and is not learned.
    pub fn observe(&mut self, gps: i64, rtc: i64, now: u64) {
        if now < self.next_ns {
            return;
        }
        let Some(delta) = gps.checked_sub(rtc) else {
            return;
        };
        if delta.unsigned_abs() >= 5 {
            return;
        }
        self.estimator.observe(gps, delta as f64 * 1_000_000.);
        let seconds = if delta.unsigned_abs() <= 1 { 3600 } else { 600 };
        self.next_ns = now.saturating_add(seconds * 1_000_000_000);
    }
}
