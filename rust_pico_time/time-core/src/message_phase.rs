//! First-byte UART phase learning from main.c. This associates UTC messages
//! with PPS; it never moves the physical pulse timestamp or indicator phase.
#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub maximum_us: i32,
    pub minimum_us: i32,
    pub margin_us: i32,
    pub std_multiplier: i32,
    pub ema_shift: u32,
    pub minimum_consistent: u8,
    pub bootstrap_samples: u32,
    pub bootstrap_maximum_us: i32,
    pub accuracy_maximum_us: i32,
    pub accuracy_rms_multiplier: u32,
    pub accuracy_rms_margin_us: u32,
}

impl Config {
    pub const DEFAULT: Self = Self {
        maximum_us: 50_000,
        minimum_us: 25_000,
        margin_us: 5_000,
        std_multiplier: 4,
        ema_shift: 3,
        minimum_consistent: 2,
        bootstrap_samples: 8,
        bootstrap_maximum_us: 250_000,
        accuracy_maximum_us: 20_000,
        accuracy_rms_multiplier: 6,
        accuracy_rms_margin_us: 5_000,
    };
}

#[derive(Clone, Copy, Debug)]
pub struct MessagePhase {
    pub average_us: i32,
    pub variance_us2: i64,
    pub samples: u32,
    pub window_us: i32,
    pub consecutive: u8,
    config: Config,
}
impl Default for MessagePhase {
    fn default() -> Self {
        Self::new()
    }
}
impl MessagePhase {
    pub const fn new() -> Self {
        Self::with_config(Config::DEFAULT)
    }
    pub const fn with_config(config: Config) -> Self {
        Self {
            average_us: 0,
            variance_us2: 0,
            samples: 0,
            window_us: config.maximum_us,
            consecutive: 0,
            config,
        }
    }
    pub fn reset(&mut self) {
        *self = Self::with_config(self.config);
    }
    pub fn qualified(&self) -> bool {
        self.consecutive >= self.config.minimum_consistent
    }
    fn bootstrapping(&self) -> bool {
        self.samples < self.config.bootstrap_samples
    }
    fn maximum_us(&self) -> i32 {
        if self.bootstrapping() {
            self.config.bootstrap_maximum_us
        } else {
            self.config.maximum_us
        }
    }
    fn minimum_us(&self, accuracy: bool) -> i32 {
        if accuracy {
            self.config.minimum_us.min(self.config.accuracy_maximum_us)
        } else {
            self.config.minimum_us
        }
    }
    pub fn update(&mut self, pps_ns: u64, message_ns: u64, accuracy: bool, rms_us: u32) {
        if pps_ns == 0 {
            return;
        }
        let phase = (message_ns as i64 - pps_ns as i64) / 1000;
        let maximum = self.maximum_us();
        if (if self.bootstrapping() {
            phase.abs()
        } else {
            (phase - self.average_us as i64).abs()
        }) > i64::from(maximum)
        {
            return;
        }
        if self.samples == 0 {
            self.average_us = phase as i32;
            self.variance_us2 = 0;
            self.samples = 1;
        } else {
            let delta = phase as i32 - self.average_us;
            self.average_us += delta >> self.config.ema_shift;
            self.variance_us2 += ((delta as i64).pow(2) - self.variance_us2) >> self.config.ema_shift;
            self.samples = self.samples.saturating_add(1);
        }
        let std_us = libm::sqrt(self.variance_us2 as f64) as i32;
        let mut window = std_us
            .saturating_mul(self.config.std_multiplier)
            .saturating_add(self.config.margin_us)
            .max(self.minimum_us(accuracy))
            .min(maximum);
        if accuracy && !self.bootstrapping() {
            let cap = rms_us
                .saturating_mul(self.config.accuracy_rms_multiplier)
                .saturating_add(self.config.accuracy_rms_margin_us)
                .max(self.config.minimum_us as u32)
                .min(self.config.accuracy_maximum_us as u32);
            window = window.min(cap as i32);
        }
        self.window_us = window;
    }
    pub fn within(&self, pps_ns: u64, message_ns: u64, accuracy: bool) -> bool {
        let pps_us = pps_ns / 1000;
        if pps_us == 0 {
            return true;
        }
        // Keep the C subtraction order: independent truncation differs from
        // truncating the signed ns delta by one us near a PPS boundary.
        let phase = (message_ns / 1000) as i64 - pps_us as i64;
        let maximum = self.maximum_us();
        let mut window = if self.window_us > 0 {
            self.window_us
        } else {
            self.config.maximum_us
        };
        let minimum = self.minimum_us(accuracy);
        if window < minimum {
            window = minimum;
        } else if window > maximum {
            window = maximum;
        }
        if self.bootstrapping() {
            phase.abs() <= i64::from(maximum)
        } else {
            (phase - self.average_us as i64).abs() <= window as i64
        }
    }
    pub fn observe(&mut self, pps_ns: u64, message_ns: u64, accuracy: bool, rms_us: u32) -> bool {
        self.update(pps_ns, message_ns, accuracy, rms_us);
        let accepted = self.within(pps_ns, message_ns, accuracy);
        self.consecutive = if accepted {
            self.consecutive.saturating_add(1)
        } else {
            0
        };
        accepted
    }
}
