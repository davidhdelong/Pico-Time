//! Long-window, capture-bounded RTC calibration against GPS PPS.
use crate::aging::Config;
use crate::{
    timing::{self, FrequencyFilter, SLOPE_WINDOW},
    NS,
};

const REFERENCE_GAP_NS: u64 = 12 * NS as u64;

/// A qualified UTC projection and the hardware PPS segment that owns it.
#[derive(Clone, Copy)]
pub struct Reference {
    pub utc_ns: i64,
    pub bound_ns: u64,
    pub pps_ns: u64,
    pub generation: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetReason {
    None,
    GpsReference,
    RtcUnavailable,
    SignalTimeout,
    CaptureGap,
    UtcDiscontinuity,
    TrimChanged,
}
impl ResetReason {
    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "NONE",
            Self::GpsReference => "GPS_REFERENCE",
            Self::RtcUnavailable => "RTC_UNAVAILABLE",
            Self::SignalTimeout => "SIGNAL_TIMEOUT",
            Self::CaptureGap => "CAPTURE_GAP",
            Self::UtcDiscontinuity => "UTC_DISCONTINUITY",
            Self::TrimChanged => "TRIM_CHANGED",
        }
    }
}

/// Public fit summary. The sample ring stays on the timing core.
#[derive(Clone, Copy)]
pub struct TrimStatus {
    pub seconds: u64,
    pub samples: u32,
    pub ppm: Option<f64>,
    pub uncertainty_ppm: f64,
    pub ready: bool,
    pub candidate: Option<i8>,
    pub resets: u32,
    pub skipped_reports: u32,
    pub last_reset: ResetReason,
}
impl TrimStatus {
    pub const EMPTY: Self = Self {
        seconds: 0,
        samples: 0,
        ppm: None,
        uncertainty_ppm: 0.,
        ready: false,
        candidate: None,
        resets: 0,
        skipped_reports: 0,
        last_reset: ResetReason::None,
    };
}

pub struct Trim32k {
    fit: FrequencyFilter,
    bounds_ns: [u32; SLOPE_WINDOW],
    origin_utc: i64,
    origin_sequence: u32,
    last_utc: i64,
    last_capture: u64,
    last_sequence: u32,
    last_report: Option<(u32, u64)>,
    last_reference: Option<Reference>,
    paused: bool,
    capture_uncertainty: f64,
    resets: u32,
    skipped_reports: u32,
    last_reset: ResetReason,
}
impl Trim32k {
    pub const fn new() -> Self {
        Self {
            fit: FrequencyFilter::new(),
            bounds_ns: [0; SLOPE_WINDOW],
            origin_utc: 0,
            origin_sequence: 0,
            last_utc: 0,
            last_capture: 0,
            last_sequence: 0,
            last_report: None,
            last_reference: None,
            paused: false,
            capture_uncertainty: 0.,
            resets: 0,
            skipped_reports: 0,
            last_reset: ResetReason::None,
        }
    }

    pub fn reset(&mut self, reason: ResetReason) {
        if self.last_capture != 0 {
            self.resets = self.resets.saturating_add(1);
            self.last_reset = reason;
        }
        self.last_capture = 0;
        self.last_report = None;
        self.last_reference = None;
        self.paused = false;
        self.fit.count = 0;
        self.fit.index = 0;
        self.fit.valid = false;
        self.fit.duration_ns = 0;
    }

    pub fn skip_report(&mut self) {
        self.skipped_reports = self.skipped_reports.saturating_add(1);
    }

    pub fn pause_reference(&mut self, now: u64) {
        if self.last_capture != 0 && !timing::edge_fresh(now, self.last_capture, REFERENCE_GAP_NS) {
            self.reset(ResetReason::GpsReference);
        }
        self.paused = true;
    }

    pub fn report(
        &mut self,
        sequence: u32,
        capture: u64,
        sample: Option<(Reference, u64)>,
        config: Config,
    ) {
        if self.last_report.is_some_and(|(seq, time)| {
            sequence.wrapping_sub(seq) != 1
                || !(995_000_000..=1_005_000_000).contains(&capture.saturating_sub(time))
        }) {
            self.reset(ResetReason::CaptureGap);
        }
        let sample = sample.filter(|(reference, bound)| {
            *bound > 0 && reference.bound_ns.saturating_add(*bound) <= 2_000_000
        });
        if let Some((reference, capture_bound)) = sample {
            if self.last_reference.is_some_and(|prior| {
                prior.generation != reference.generation || reference.pps_ns < prior.pps_ns
            }) {
                self.reset(ResetReason::GpsReference);
            }
            // Two RTC reports can fall on the same side of a GPS edge.
            // Do not use one PPS to claim two independent observations.
            if self
                .last_reference
                .is_some_and(|prior| prior.pps_ns == reference.pps_ns)
            {
                self.pause_reference(capture);
                self.skip_report();
            } else {
                // Every physical RTC report was checked above. A short pause in
                // UART/UTC qualification may be bridged on the same PPS segment
                // only if the two qualified UTC projections agree with the count.
                self.observe_inner(
                    sequence,
                    capture,
                    reference.utc_ns,
                    reference.bound_ns + capture_bound,
                    config,
                    REFERENCE_GAP_NS,
                );
                self.last_reference = Some(reference);
                self.paused = false;
            }
        } else {
            self.pause_reference(capture);
            self.skip_report();
        }
        self.last_report = Some((sequence, capture));
    }

    pub fn observe(&mut self, sequence: u32, capture: u64, utc: i64, bound: u64, config: Config) {
        self.observe_inner(sequence, capture, utc, bound, config, 2_500_000_000);
    }

    fn observe_inner(
        &mut self, sequence: u32, capture: u64, utc: i64, bound: u64, config: Config, gap: u64,
    ) {
        if capture == 0 || utc <= 0 || bound == 0 || bound > 2_000_000 {
            self.skip_report();
            return;
        }
        let reports = sequence.wrapping_sub(self.last_sequence);
        if self.last_capture != 0 {
            if capture <= self.last_capture
                || !timing::edge_fresh(capture, self.last_capture, gap)
                || reports == 0
                || u64::from(reports) * NS as u64 >= gap
            {
                self.reset(ResetReason::CaptureGap);
            } else if (utc - self.last_utc - i64::from(reports) * NS).abs() > 1_000_000 {
                self.reset(ResetReason::UtcDiscontinuity);
            }
        }
        if self.last_capture == 0 {
            self.origin_utc = utc;
            self.origin_sequence = sequence;
        }
        self.last_utc = utc;
        self.last_capture = capture;
        self.last_sequence = sequence;

        // Each report represents 32768 physical cycles. Late reports indicate
        // a slow oscillator. UTC, derived from baseline PPS, is the fit axis.
        let phase =
            utc - self.origin_utc - i64::from(sequence.wrapping_sub(self.origin_sequence)) * NS;
        let index = self.fit.index as usize;
        if self
            .fit
            .observe_at_interval(utc as u64, phase, config.sample_interval_ns())
        {
            self.bounds_ns[index] = bound as u32;
            if self.fit.valid {
                let count = self.fit.count as usize;
                let start = if count == SLOPE_WINDOW {
                    self.fit.index as usize
                } else {
                    0
                };
                let base = self.fit.time_ns[start];
                let relative = |t: u64| (t - base) as f64 / 1e9;
                let times = &self.fit.time_ns[..count];
                let mean = times.iter().map(|&t| relative(t)).sum::<f64>() / count as f64;
                let (mut sum_sq, mut error) = (0., 0.);
                for (&t, &bound) in times.iter().zip(&self.bounds_ns) {
                    let x = relative(t) - mean;
                    sum_sq += x * x;
                    error += x.abs() * (f64::from(bound) / 1000.);
                }
                // An endpoint bias can change the slope without increasing
                // regression residuals, so add a separate capture bound.
                self.capture_uncertainty = error / sum_sq;
            }
        }
    }

    pub fn status(&self, now: u64, current: i8, config: Config) -> TrimStatus {
        let mut status = TrimStatus {
            resets: self.resets,
            skipped_reports: self.skipped_reports,
            last_reset: self.last_reset,
            ..TrimStatus::EMPTY
        };
        if !timing::edge_fresh(now, self.last_capture, REFERENCE_GAP_NS) {
            return status;
        }
        status.seconds = self.fit.duration_ns / NS as u64;
        status.samples = self.fit.count;
        if !self.fit.valid || !self.capture_uncertainty.is_finite() {
            return status;
        }
        let ppm = self.fit.frequency_error_ppm;
        let uncertainty = self.fit.uncertainty_ppm + self.capture_uncertainty;
        status.ppm = Some(ppm);
        status.uncertainty_ppm = uncertainty;
        status.ready = !self.paused
            && timing::edge_fresh(now, self.last_capture, 2_500_000_000)
            && config.enabled
            && config.valid()
            && self.fit.duration_ns >= config.window_ns().max(21_600 * NS as u64)
            && self.fit.count >= config.min_samples
            && uncertainty <= config.max_uncertainty_ppm.min(0.05);
        if status.ready
            && ppm.abs() >= 3. * uncertainty
            && ppm.abs() - uncertainty > config.ppm_per_lsb / 2.
        {
            let corrected = if config.invert { -ppm } else { ppm };
            let delta = timing::aging_delta(
                corrected,
                config.ppm_per_lsb,
                config.max_step.min(1),
                current,
            );
            status.candidate = (delta != 0).then_some((i32::from(current) + delta) as i8);
        }
        status
    }
}

impl Default for Trim32k {
    fn default() -> Self {
        Self::new()
    }
}
