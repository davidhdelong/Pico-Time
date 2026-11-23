//! First-byte UART phase learning from main.c. This associates UTC messages
//! with PPS; it never moves the physical pulse timestamp or indicator phase.
#[derive(Clone, Copy, Debug)]
pub struct MessagePhase {
    pub average_us: i32,
    pub variance_us2: i64,
    pub samples: u32,
    pub window_us: i32,
    pub consecutive: u8,
}
impl Default for MessagePhase {
    fn default() -> Self {
        Self::new()
    }
}
impl MessagePhase {
    pub const fn new() -> Self {
        Self {
            average_us: 0,
            variance_us2: 0,
            samples: 0,
            window_us: 50_000,
            consecutive: 0,
        }
    }
    pub fn reset(&mut self) {
        *self = Self::new();
    }
    fn maximum_us(&self) -> i64 {
        if self.samples < 8 {
            250_000
        } else {
            50_000
        }
    }
    pub fn update(&mut self, pps_ns: u64, message_ns: u64, accuracy: bool, _rms_us: u32) {
        if pps_ns == 0 {
            return;
        }
        let phase = (message_ns as i64 - pps_ns as i64) / 1000;
        let maximum = self.maximum_us();
        if (if self.samples < 8 {
            phase.abs()
        } else {
            (phase - self.average_us as i64).abs()
        }) > maximum
        {
            return;
        }
        if self.samples == 0 {
            self.average_us = phase as i32;
            self.variance_us2 = 0;
            self.samples = 1;
        } else {
            let delta = phase as i32 - self.average_us;
            self.average_us += delta >> 3;
            self.variance_us2 += ((delta as i64).pow(2) - self.variance_us2) >> 3;
            self.samples = self.samples.saturating_add(1);
        }
        let std_us = libm::sqrt(self.variance_us2 as f64) as i32;
        let minimum = if accuracy { 20_000 } else { 25_000 };
        let mut window = (4 * std_us + 5000).max(minimum).min(maximum as i32);
        if accuracy && self.samples >= 8 {
            // C clamps against the normal 25 ms minimum before applying the
            // accuracy maximum of 20 ms, so the cap is always 20 ms by default.
            window = window.min(20_000);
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
            50_000
        };
        let minimum = if accuracy { 20_000 } else { 25_000 };
        if window < minimum {
            window = minimum;
        } else if window > maximum as i32 {
            window = maximum as i32;
        }
        if self.samples < 8 {
            phase.abs() <= maximum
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
