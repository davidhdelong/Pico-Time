//! PPS frequency predictor with the P4's causal validation and transition rules.
use crate::servo::{MAX_PERIOD, MIN_PERIOD};

const BLOCK: u64 = 16;
const BLOCKS: usize = 32;
const VALIDATION: usize = 64;

#[derive(Clone, Copy, Default)]
pub struct Status {
    pub active: bool,
    pub validation_samples: usize,
    pub correction_ns: f64,
    pub learned_rmse_ns: f64,
    pub baseline_rmse_ns: f64,
    pub switches: u32,
    pub guard_rejections: u32,
}
impl Status {
    pub const EMPTY: Self = Self {
        active: false,
        validation_samples: 0,
        correction_ns: 0.,
        learned_rmse_ns: 0.,
        baseline_rmse_ns: 0.,
        switches: 0,
        guard_rejections: 0,
    };
}

pub struct Learner {
    blocks: [f64; BLOCKS],
    errors: [[f64; 2]; VALIDATION],
    sums: [f64; 2],
    samples: u64,
    block_sum: u64,
    forecast: Option<f64>,
    intercept: f64,
    slope: f64,
    fitted: bool,
    scored: usize,
    next_score: usize,
    streak: u8,
    status: Status,
}

impl Learner {
    pub const fn new() -> Self {
        Self {
            blocks: [0.; BLOCKS],
            errors: [[0.; 2]; VALIDATION],
            sums: [0.; 2],
            samples: 0,
            block_sum: 0,
            forecast: None,
            intercept: 0.,
            slope: 0.,
            fitted: false,
            scored: 0,
            next_score: 0,
            streak: 0,
            status: Status::EMPTY,
        }
    }

    pub fn reset(&mut self) {
        // Old ring entries are overwritten before any calculation uses them.
        self.samples = 0;
        self.block_sum = 0;
        self.forecast = None;
        self.fitted = false;
        self.clear_scores();
    }

    fn select(&mut self, active: bool) {
        if self.status.active != active {
            self.status.switches = self.status.switches.saturating_add(1);
            self.status.active = active;
        }
    }

    fn clear_scores(&mut self) {
        self.sums = [0.; 2];
        self.scored = 0;
        self.next_score = 0;
        self.streak = 0;
        self.select(false);
        self.status.correction_ns = 0.;
    }

    pub fn status(&self) -> Status {
        let mut status = self.status;
        status.validation_samples = self.scored;
        if self.scored != 0 {
            status.learned_rmse_ns = libm::sqrt(self.sums[0].max(0.) / self.scored as f64);
            status.baseline_rmse_ns = libm::sqrt(self.sums[1].max(0.) / self.scored as f64);
        }
        status
    }

    fn fit(&mut self, total: u64) {
        let count = total.min(BLOCKS as u64) as usize;
        if count < 8 {
            return;
        }
        let (mut sx, mut sy, mut sxx, mut sxy) = (0., 0., 0., 0.);
        for i in 0..count {
            let x = (i as f64 - (count - 1) as f64) * BLOCK as f64;
            let y = self.blocks[((total - count as u64 + i as u64) % BLOCKS as u64) as usize];
            sx += x;
            sy += y;
            sxx += x * x;
            sxy += x * y;
        }
        let n = count as f64;
        self.slope = (n * sxy - sx * sy) / (n * sxx - sx * sx);
        self.intercept = (sy - self.slope * sx) / n;
        self.fitted = self.slope.abs() <= 100. && plausible(1e9 + self.intercept);
    }

    /// Baseline forecast must be the prediction made before observing `measured`.
    pub fn observe(&mut self, measured: u64, prediction: i64, baseline: u64) -> u32 {
        if !plausible(measured as f64)
            || !plausible(prediction as f64)
            || !plausible(baseline as f64)
        {
            self.reset();
            return baseline as u32;
        }
        if let Some(forecast) = self.forecast {
            let learned = measured as f64 - forecast;
            let original = measured as f64 - prediction as f64;
            if learned.abs() > original.abs() + 2000. {
                self.status.guard_rejections = self.status.guard_rejections.saturating_add(1);
                self.clear_scores();
            } else {
                let errors = [learned * learned, original * original];
                for (i, error) in errors.into_iter().enumerate() {
                    if self.scored == VALIDATION {
                        self.sums[i] -= self.errors[self.next_score][i];
                    }
                    self.sums[i] = (self.sums[i] + error).max(0.);
                }
                self.errors[self.next_score] = errors;
                self.scored = (self.scored + 1).min(VALIDATION);
                self.next_score = (self.next_score + 1) % VALIDATION;
            }
        }
        self.samples += 1;
        self.block_sum += measured;
        if self.samples.is_multiple_of(BLOCK) {
            let total = self.samples / BLOCK;
            self.blocks[((total - 1) % BLOCKS as u64) as usize] =
                self.block_sum as f64 / BLOCK as f64 - 1e9;
            self.block_sum = 0;
            self.fit(total);
        }
        let forecast = 1e9 + self.intercept + self.slope * ((self.samples % BLOCK) as f64 + 8.5);
        self.forecast = (self.fitted && plausible(forecast)).then_some(forecast);
        if self.forecast.is_none() {
            self.clear_scores();
            return baseline as u32;
        }
        let delta = forecast - baseline as f64;
        if self.scored < VALIDATION || delta.abs() > 8000. {
            self.select(false);
            self.streak = 0;
            self.status.correction_ns = 0.;
            return baseline as u32;
        }
        let change = if self.status.active {
            self.sums[0] >= 0.95 * self.sums[1]
        } else {
            self.sums[0] < 0.85 * self.sums[1]
        };
        self.streak = if change { self.streak + 1 } else { 0 };
        if self.streak == 30 {
            self.select(!self.status.active);
            self.streak = 0;
        }
        let target = if self.status.active { 0.25 * delta } else { 0. };
        self.status.correction_ns += (target - self.status.correction_ns).clamp(-25., 25.);
        let corrected = baseline as f64 + libm::round(self.status.correction_ns);
        if !plausible(corrected) {
            self.select(false);
            self.status.correction_ns = 0.;
            self.streak = 0;
            return baseline as u32;
        }
        corrected as u32
    }
}

impl Default for Learner {
    fn default() -> Self {
        Self::new()
    }
}

fn plausible(value: f64) -> bool {
    (MIN_PERIOD as f64..=MAX_PERIOD as f64).contains(&value)
}
