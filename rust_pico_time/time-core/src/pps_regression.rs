//! Rolling PPS frequency fit matching esp32_p4_ntp/main/p4_regression.c.
use crate::servo::{MAX_PERIOD, MIN_PERIOD};

const WINDOW: usize = 64;
const MIN_EDGES: usize = 16;
const NOMINAL: u64 = 1_000_000_000;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Regression {
    edges: [u64; WINDOW],
    next: u32,
    pub count: u32,
    pub period_ns: u32,
    pub prunes: u32,
    pub rate_sigma_ppb: f64,
    pub residual_sigma_ns: f64,
    pub ready: bool,
}

impl Regression {
    pub const fn new() -> Self {
        Self {
            edges: [0; WINDOW],
            next: 0,
            count: 0,
            period_ns: NOMINAL as u32,
            prunes: 0,
            rate_sigma_ppb: 0.0,
            residual_sigma_ns: 0.0,
            ready: false,
        }
    }

    pub fn reset(&mut self) {
        self.next = 0;
        self.count = 0;
        self.ready = false;
    }

    fn edge(&self, age: usize) -> u64 {
        self.edges[(self.next as usize + WINDOW - 1 - age) % WINDOW]
    }

    pub fn observe(&mut self, edge: u64) -> Option<u32> {
        if self.count != 0
            && !(MIN_PERIOD..=MAX_PERIOD).contains(&edge.saturating_sub(self.edge(0)))
        {
            self.reset();
        }
        self.edges[self.next as usize] = edge;
        self.next = (self.next + 1) % WINDOW as u32;
        self.count = (self.count + 1).min(WINDOW as u32);
        if self.count < MIN_EDGES as u32 {
            return None;
        }

        let (mut rate, mut sigma, mut moment, runs) = self.fit(edge);
        if self.count >= 2 * MIN_EDGES as u32 && (2..=4).contains(&runs) {
            // Correlated residuals indicate a change in oscillator rate.
            self.count /= 2;
            self.prunes = self.prunes.saturating_add(1);
            (rate, sigma, moment, _) = self.fit(edge);
        }
        let period = NOMINAL as f64 + rate;
        self.ready = (MIN_PERIOD as f64..=MAX_PERIOD as f64).contains(&period);
        if !self.ready {
            return None;
        }
        self.period_ns = (period + 0.5) as u32;
        self.rate_sigma_ppb = sigma / libm::sqrt(moment);
        self.residual_sigma_ns = sigma;
        Some(self.period_ns)
    }

    fn fit(&self, newest: u64) -> (f64, f64, f64, u32) {
        let n = self.count as usize;
        // Subtract nominal elapsed time in integer nanoseconds before the fit.
        let residual =
            |age: usize| (age as u64 * NOMINAL) as i64 - (newest - self.edge(age)) as i64;
        let mean_age = (n - 1) as f64 / 2.0;
        let mut sum = 0.0;
        let mut covariance = 0.0;
        for age in 0..n {
            let y = residual(age) as f64;
            sum += y;
            covariance += (mean_age - age as f64) * y;
        }
        let moment = (n * (n * n - 1)) as f64 / 12.0;
        let rate = covariance / moment;
        let offset = sum / n as f64 + rate * mean_age;
        let mut squared = 0.0;
        let mut previous_sign = 0;
        let mut runs = 0;
        for age in 0..n {
            let error = residual(age) as f64 - (offset - rate * age as f64);
            squared += error * error;
            let sign = i32::from(error > 100.0) - i32::from(error < -100.0);
            if sign != 0 {
                runs += u32::from(sign != previous_sign);
                previous_sign = sign;
            }
        }
        let sigma = libm::sqrt(squared / (n - 2) as f64).max(100.0);
        (rate, sigma, moment, runs)
    }
}

impl Default for Regression {
    fn default() -> Self {
        Self::new()
    }
}
