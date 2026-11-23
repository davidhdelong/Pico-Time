//! RTC hardware aging calibration policy; all inputs remain UTC/frequency data.
#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub enabled: bool,
    pub invert: bool,
    pub window_seconds: u32,
    pub min_samples: u32,
    pub max_step: u32,
    pub ppm_per_lsb: f64,
    pub max_uncertainty_ppm: f64,
}
impl Default for Config {
    fn default() -> Self {
        Self::DEFAULT
    }
}
impl Config {
    pub const DEFAULT: Self = Self {
        enabled: true,
        invert: false,
        window_seconds: 21600,
        min_samples: 6,
        max_step: 4,
        ppm_per_lsb: 0.1,
        max_uncertainty_ppm: 0.05,
    };
    pub fn valid(self) -> bool {
        self.max_step <= 255
            && self.ppm_per_lsb.is_finite()
            && self.ppm_per_lsb > 0.
            && self.max_uncertainty_ppm.is_finite()
            && self.max_uncertainty_ppm >= 0.
    }
    pub const fn window_ns(self) -> u64 {
        self.window_seconds as u64 * 1_000_000_000
    }
}
