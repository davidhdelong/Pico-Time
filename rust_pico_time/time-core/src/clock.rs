use crate::{
    frequency_learning::Learner,
    message_phase::MessagePhase,
    pps_regression::Regression,
    servo::{Accuracy, Servo},
    timing::{
        self, Continuity, FrequencyFilter, Holdover, HoldoverPolicy, Observation, PhaseFilter,
        Quality, Recovery, SelectedTime,
    },
    uncertainty::{self, EdgeBracket, Uncertainty},
    NS,
};

#[derive(Clone, Copy)]
pub struct ReferencePolicy {
    pub pps_timeout_ns: u64,
    pub gps_message_timeout_ns: u64,
    pub sqw_timeout_ns: u64,
    pub recovery_good_pulses: u32,
}

impl ReferencePolicy {
    pub const DEFAULT: Self = Self {
        pps_timeout_ns: 1_500_000_000,
        gps_message_timeout_ns: 10_000_000_000,
        sqw_timeout_ns: 2_500_000_000,
        recovery_good_pulses: Recovery::DEFAULT_GOOD_PULSES,
    };
}

#[derive(Clone, Copy)]
struct Calendar {
    valid: bool,
    epoch: i64,
    sampled_ns: u64,
}
impl Calendar {
    const fn new() -> Self {
        Self {
            valid: false,
            epoch: 0,
            sampled_ns: 0,
        }
    }
}

#[derive(Clone, Copy)]
struct PendingPps {
    edge_ns: u64,
    epoch_s: i64,
    period_ns: u32,
    baseline_period_ns: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RtcReject {
    None,
    PhaseRange,
    PhaseOutlier,
    SqwPeriod,
    SqwTimeout,
    SqwCapture,
}
impl RtcReject {
    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "NONE",
            Self::PhaseRange => "PHASE_RANGE",
            Self::PhaseOutlier => "PHASE_OUTLIER",
            Self::SqwPeriod => "SQW_PERIOD",
            Self::SqwTimeout => "SQW_TIMEOUT",
            Self::SqwCapture => "SQW_CAPTURE",
        }
    }
}
#[derive(Clone, Copy)]
pub struct RtcDiagnostics {
    pub calendar_valid: bool,
    pub phase_error_ns: i64,
    pub phase_rejects: u32,
    pub last_reject: RtcReject,
    pub phase_known: bool,
}

#[derive(Clone, Copy)]
pub struct Clock {
    pub last_pps: u64,
    pub last_fix_pps: u64,
    pub pulses: u64,
    pub fixes: u64,
    pub rejected: u64,
    pub samples: u32,
    pub phase_ns: i64,
    pub frequency_ppb: f64,
    pub servo: Servo,
    pub regression_monitor: bool,
    pub regression: Regression,
    pub regression_seeded: bool,
    regression_last_edge: u64,
    regression_previous_outlier: bool,
    regression_suspect_period: u64,
    regression_suspects: u8,
    pub message_phase: MessagePhase,
    pub accuracy: Accuracy,
    pub last_utc_message_ns: u64,
    last_paired_utc_message_ns: u64,
    pub pps_timing_ticks: u32,
    last_fix_pulse_count: u64,
    pub trusted_pps: u64,
    trusted_epoch: i64,
    trusted_period: u32,
    trusted_baseline_period: u32,
    trim_pps_generation: u32,
    trim_pps_intervals: u32,
    pending_pps: Option<PendingPps>,
    pub pps_bound_deferrals: u64,
    utc_anchor_valid: bool,
    raw_epoch: i64,
    raw_epoch_known: bool,
    previous_epoch: i64,
    pub rtc_mono: u64,
    pub rtc_samples: u32,
    pub rtc_period_ns: f64,
    pub rtc_jitter_ns: i64,
    pub rtc_frequency_ppb: f64,
    pub holdover_since: u64,
    pub holdover_started: bool,
    pub rtc_phase: PhaseFilter,
    pub rtc_frequency: FrequencyFilter,
    pub rtc_frequency_interval_ns: u64,
    pub holdover: Holdover,
    pub holdover_policy: HoldoverPolicy,
    pub reference_policy: ReferencePolicy,
    pub continuity: Continuity,
    pub recovery: Recovery,
    rtc_epoch: i64,
    rtc_phase_ns: i64,
    rtc_qualified_ns: u64,
    rtc_reference_error_ns: u64,
    rtc_reference_epoch: i64,
    rtc_fast_ppm: f64,
    rtc_uncertainty_ppm: f64,
    rtc_last_gnss_ns: u64,
    rtc_last_reference_pps: u64,
    rtc_polarity: Option<bool>,
    rtc_bad_phase: u8,
    rtc_period_valid: bool,
    rtc_calendar: Calendar,
    gps_calendar: Calendar,
    signal_period_ns: f64,
    signal_last_ns: u64,
    signal_valid: bool,
    pub source_changes: u32,
    previous_quality: Quality,
    pub pps_brackets: [EdgeBracket; 2],
    pub physical_bounds_required: bool,
    pub last_aging_adjust_ns: u64,
    rtc_phase_error_ns: i64,
    rtc_phase_reject_total: u32,
    rtc_last_reject: RtcReject,
    rtc_holdover_frequency_valid: bool,
    rtc_last_observed_ns: u64,
}
impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}
impl Clock {
    pub const fn new() -> Self {
        Self {
            last_pps: 0,
            last_fix_pps: 0,
            pulses: 0,
            fixes: 0,
            rejected: 0,
            samples: 0,
            phase_ns: 0,
            frequency_ppb: 0.,
            servo: Servo::new(),
            regression_monitor: false,
            regression: Regression::new(),
            regression_seeded: false,
            regression_last_edge: 0,
            regression_previous_outlier: false,
            regression_suspect_period: 0,
            regression_suspects: 0,
            message_phase: MessagePhase::new(),
            accuracy: Accuracy::inactive(),
            last_utc_message_ns: 0,
            last_paired_utc_message_ns: 0,
            pps_timing_ticks: 0,
            last_fix_pulse_count: 0,
            trusted_pps: 0,
            trusted_epoch: 0,
            trusted_period: 1_000_000_000,
            trusted_baseline_period: 1_000_000_000,
            trim_pps_generation: 0,
            trim_pps_intervals: 0,
            pending_pps: None,
            pps_bound_deferrals: 0,
            utc_anchor_valid: false,
            raw_epoch: 0,
            raw_epoch_known: false,
            previous_epoch: 0,
            rtc_mono: 0,
            rtc_samples: 0,
            rtc_period_ns: NS as f64,
            rtc_jitter_ns: 0,
            rtc_frequency_ppb: 0.,
            holdover_since: 0,
            holdover_started: false,
            rtc_phase: PhaseFilter::new(),
            rtc_frequency: FrequencyFilter::new(),
            rtc_frequency_interval_ns: timing::SLOPE_INTERVAL_NS,
            holdover: Holdover {
                active: false,
                start_ns: 0,
                initial_error_ns: 0,
                frequency_uncertainty_ppm: 0.,
            },
            holdover_policy: HoldoverPolicy::DEFAULT,
            reference_policy: ReferencePolicy::DEFAULT,
            continuity: Continuity {
                initialized: false,
                counter_ns: 0,
                utc_ns: 0,
                residual_ns: 0,
                rate: 1.,
            },
            recovery: Recovery {
                last_edge_ns: 0,
                good_pulses: 0,
                locked: false,
            },
            rtc_epoch: 0,
            rtc_phase_ns: 0,
            rtc_qualified_ns: 0,
            rtc_reference_error_ns: 0,
            rtc_reference_epoch: 0,
            rtc_fast_ppm: 0.,
            rtc_uncertainty_ppm: 5.,
            rtc_last_gnss_ns: 0,
            rtc_last_reference_pps: 0,
            rtc_polarity: None,
            rtc_bad_phase: 0,
            rtc_period_valid: false,
            rtc_calendar: Calendar::new(),
            gps_calendar: Calendar::new(),
            signal_period_ns: 0.,
            signal_last_ns: 0,
            signal_valid: false,
            source_changes: 0,
            previous_quality: Quality::None,
            pps_brackets: [EdgeBracket {
                low_ns: 0,
                high_ns: 0,
            }; 2],
            physical_bounds_required: false,
            last_aging_adjust_ns: 0,
            rtc_phase_error_ns: 0,
            rtc_phase_reject_total: 0,
            rtc_last_reject: RtcReject::None,
            rtc_holdover_frequency_valid: false,
            rtc_last_observed_ns: 0,
        }
    }

    pub fn invalidate_rtc(&mut self) {
        self.rtc_phase = PhaseFilter::new();
        self.rtc_frequency = FrequencyFilter::new();
        self.rtc_samples = 0;
        self.rtc_mono = 0;
        self.rtc_polarity = None;
        self.rtc_bad_phase = 0;
        self.rtc_qualified_ns = 0;
        self.rtc_last_gnss_ns = 0;
        self.rtc_last_reference_pps = 0;
        self.rtc_period_valid = false;
        self.rtc_period_ns = NS as f64;
        self.rtc_fast_ppm = 0.;
        self.rtc_uncertainty_ppm = 5.;
        self.signal_valid = false;
        self.rtc_holdover_frequency_valid = false;
    }
    pub fn rtc_diagnostics(&self) -> RtcDiagnostics {
        RtcDiagnostics {
            calendar_valid: self.rtc_calendar.valid,
            phase_error_ns: self.rtc_phase_error_ns,
            phase_rejects: self.rtc_phase_reject_total,
            last_reject: self.rtc_last_reject,
            phase_known: self.rtc_polarity.is_some(),
        }
    }
    pub fn rtc_capture_fault(&mut self) {
        self.rtc_last_reject = RtcReject::SqwCapture;
        self.invalidate_rtc();
    }
    pub fn rtc_observed(&mut self, now: u64) {
        self.rtc_last_observed_ns = self.rtc_last_observed_ns.max(now);
    }
    pub fn rtc_frequency_report(&self) -> (bool, f64, f64) {
        if self.holdover.active {
            (
                self.rtc_holdover_frequency_valid,
                self.rtc_fast_ppm,
                self.holdover.frequency_uncertainty_ppm,
            )
        } else {
            (
                self.rtc_frequency.valid,
                self.rtc_frequency.frequency_error_ppm,
                self.rtc_frequency.uncertainty_ppm,
            )
        }
    }
    fn reset_regression(&mut self) {
        self.regression.reset();
        self.regression_seeded = false;
        self.regression_last_edge = 0;
        self.regression_previous_outlier = false;
        self.regression_suspects = 0;
    }

    fn train_regression(&mut self, edge: u64) {
        let interval = edge.saturating_sub(self.regression_last_edge);
        self.regression_last_edge = edge;
        if !(crate::servo::MIN_PERIOD..=crate::servo::MAX_PERIOD).contains(&interval) {
            self.regression.reset();
            self.regression_previous_outlier = false;
            self.regression_suspects = 0;
            self.regression.observe(edge);
            return;
        }
        // A displaced edge corrupts the periods on both sides. The P4 guard
        // retains the last trained rate until another contiguous fit qualifies.
        let threshold = self.servo.mad_ns().saturating_mul(8).max(2_000);
        let outlier = self.regression_seeded
            && interval.abs_diff(u64::from(self.regression.period_ns)) > threshold;
        if outlier && self.regression_suspect_period.abs_diff(interval) <= 1_000 {
            self.regression_suspects = self.regression_suspects.saturating_add(1);
        } else {
            self.regression_suspects = u8::from(outlier);
        }
        self.regression_suspect_period = interval;
        let confirmed = self.regression_suspects >= 3;
        let train = confirmed || (!outlier && !self.regression_previous_outlier);
        self.regression_previous_outlier = outlier && !confirmed;
        if self.regression_suspects == 3 {
            self.regression.reset();
            self.regression_seeded = false;
        }
        if train {
            self.regression_seeded |= self.regression.observe(edge).is_some();
        } else {
            self.regression.reset();
        }
    }

    pub fn capture_fault(&mut self) {
        self.trim_pps_generation = self.trim_pps_generation.wrapping_add(1);
        self.trim_pps_intervals = 0;
        self.samples = 0;
        self.last_pps = 0;
        self.recovery = Recovery::default();
        self.servo.recover();
        self.reset_regression();
        self.message_phase.reset();
        self.accuracy = Accuracy::inactive();
        self.trusted_pps = 0;
        self.pending_pps = None;
        self.utc_anchor_valid = false;
        self.raw_epoch_known = false;
        self.pps_timing_ticks = 0;
        self.rejected += 1;
        // RTC mapping uses the independent monotonic counter and survives GNSS
        // capture faults. Discarding it here would defeat holdover on PPS loss.
    }
    pub fn gnss_reconfigured(&mut self, now: u64) {
        self.tick(now);
        self.clear_message_reference();
        self.raw_epoch_known = false;
        self.last_fix_pps = 0;
        self.last_fix_pulse_count = 0;
        self.gps_calendar = Calendar::new();
        self.trusted_pps = 0;
        self.tick(now);
    }

    pub fn message_fault(&mut self) {
        self.clear_message_reference();
        self.rejected = self.rejected.saturating_add(1);
        // The last trusted edge expires normally after a UART fault.
    }

    fn clear_message_reference(&mut self) {
        self.reset_regression();
        self.pending_pps = None;
        self.samples = 0;
        self.message_phase.reset();
        self.utc_anchor_valid = false;
        self.last_utc_message_ns = 0;
        self.last_paired_utc_message_ns = 0;
        self.pps_timing_ticks = 0;
        self.accuracy = Accuracy::inactive();
        self.recovery = Recovery::default();
    }
    pub fn pulse(&mut self, mono: u64) {
        self.pulse_at(mono, mono);
    }
    pub fn pulse_at(&mut self, mono: u64, observed: u64) {
        self.pulse_at_inner(mono, observed, None);
    }
    pub fn pulse_with_learning(&mut self, mono: u64, observed: u64, learning: &mut Learner) {
        self.pulse_at_inner(mono, observed, Some(learning));
    }
    fn pulse_at_inner(&mut self, mono: u64, observed: u64, learning: Option<&mut Learner>) {
        // Finish the previous source/rate segment before changing its period.
        self.tick(observed);
        self.pending_pps = None;
        let previous = self.last_pps;
        let valid_interval = self.last_pps == 0
            || (995_000_000..=1_005_000_000).contains(&mono.saturating_sub(self.last_pps));
        if !valid_interval {
            self.reset_regression();
            self.servo.discard_rate_candidate();
            self.samples = 0;
            self.message_phase.reset();
            self.accuracy = Accuracy::inactive();
            self.utc_anchor_valid = false;
        }
        self.last_pps = mono;
        self.pulses += 1;
        if valid_interval && self.gps_message_fresh(mono) {
            self.pps_timing_ticks = self.pps_timing_ticks.saturating_add(1);
        } else {
            self.pps_timing_ticks = 0;
        }
        if self.raw_epoch_known {
            self.raw_epoch =
                self.previous_epoch + self.pulses.saturating_sub(self.last_fix_pulse_count) as i64;
        }
        if self.samples > 0 && self.message_phase.qualified() {
            self.utc_anchor_valid = true;
        }
        let prediction = self.servo.period_ns as i64 + self.servo.rate_ns_per_sec;
        let servo_accepted = valid_interval
            && previous != 0
            && self.last_fix_pps != 0
            && if learning.is_some() {
                self.servo.update_fractional(mono - previous)
            } else {
                self.servo.update(mono - previous)
            };
        if servo_accepted {
            self.frequency_ppb = self.servo.frequency_ppb();
            self.trim_pps_intervals = self.trim_pps_intervals.saturating_add(1);
        } else if previous != 0 {
            self.trim_pps_generation = self.trim_pps_generation.wrapping_add(1);
            self.trim_pps_intervals = 0;
        }
        let accepted = servo_accepted && self.raw_pps_locked(mono);
        let baseline = self.servo.period_ns as u32;
        let mut served = baseline;
        if let Some(learner) = learning {
            // Training requires a consecutive interval from a previously
            // published PPS. The new estimate goes through normal edge proof.
            if accepted && previous == self.trusted_pps && self.recovery.locked {
                served = learner.observe(mono - previous, prediction, u64::from(baseline));
            } else {
                learner.reset();
            }
        }
        if self.recovery.observe_with_required(mono, accepted, self.reference_policy.recovery_good_pulses) {
            if self.physical_bounds_required
                && (mono > observed || !uncertainty::placement(mono, &self.pps_brackets).valid)
            {
                self.pps_bound_deferrals = self.pps_bound_deferrals.saturating_add(1);
            }
            self.pending_pps = Some(PendingPps {
                edge_ns: mono,
                epoch_s: self.pps_epoch().unwrap_or(0),
                period_ns: served,
                baseline_period_ns: baseline,
            });
        }
        if self.pps_timing_ticks & 3 == 0 {
            self.accuracy = self.servo.accuracy(self.raw_pps_locked(mono));
        }
        self.tick(observed);
    }

    pub fn gps_calendar_sample(&mut self, seconds: i64, now: u64) {
        if (946_684_800..4_102_444_800).contains(&seconds) {
            self.gps_calendar = Calendar {
                valid: true,
                epoch: seconds,
                sampled_ns: now,
            };
        }
        self.tick(now);
    }
    pub fn fresh_gps_calendar(&self, now: u64) -> Option<i64> {
        (self.gps_calendar.valid
            && now >= self.gps_calendar.sampled_ns
            && now - self.gps_calendar.sampled_ns <= 3_000_000_000)
            .then_some(self.gps_calendar.epoch)
    }
    pub fn rtc_calendar_sample(&mut self, seconds: Option<i64>, now: u64) {
        self.rtc_calendar = Calendar {
            valid: seconds.is_some(),
            epoch: seconds.unwrap_or(0),
            sampled_ns: now,
        };
        if seconds.is_none() {
            self.invalidate_rtc();
        }
        self.tick(now);
    }
    /// Called after checksum and UTC/calendar validity, independently of position.
    pub fn fix(&mut self, seconds: i64, message_start: u64, now: u64) -> bool {
        if !(946_684_800..4_102_444_800).contains(&seconds)
            || message_start > now
            || now - message_start > 500_000_000
        {
            self.rejected += 1;
            return false;
        }
        // Commit the old served segment at the real update instant before any
        // newly learned rate/epoch can affect it. Historical RX queries remain
        // read-only, exactly as the original continuity helper requires.
        self.tick(now);
        self.gps_calendar_sample(seconds, message_start);
        self.last_utc_message_ns = now;
        let p = self.last_pps;
        if p == 0 || p == self.last_fix_pps || message_start < p || message_start - p > 900_000_000
        {
            self.rejected += 1;
            return false;
        }
        if !self
            .message_phase
            .observe(p, message_start, self.accuracy.active, self.accuracy.rms_us)
        {
            self.rejected += 1;
            return false;
        }
        let contiguous = self.last_fix_pps != 0 && self.pps_epoch() == Some(seconds);
        if !contiguous || self.samples == 0 {
            self.reset_regression();
            self.samples = 1;
            self.phase_ns = 0;
            self.recovery.observe(p, false);
        } else {
            // C anchors the raw PPS model to its integer UTC label; bounded
            // continuity slew, rather than a second phase servo, serves UTC.
            self.phase_ns = 0;
            self.samples = self.samples.saturating_add(1);
        }
        self.last_fix_pps = p;
        self.last_paired_utc_message_ns = now;
        self.last_fix_pulse_count = self.pulses;
        self.previous_epoch = seconds;
        // Initialize calendar metadata once; later UART corrections are
        // consumed by the next physical edge, never another mid-second blink.
        if !self.raw_epoch_known {
            self.raw_epoch = seconds;
            self.raw_epoch_known = true;
        }
        self.fixes += 1;
        self.tick(now);
        true
    }
    pub fn gps_locked(&self, now: u64) -> bool {
        self.raw_pps_locked(now) && self.recovery.locked
    }
    pub fn pps_present(&self, now: u64) -> bool {
        timing::edge_fresh(now, self.last_pps, self.reference_policy.pps_timeout_ns)
    }
    pub fn gps_message_fresh(&self, now: u64) -> bool {
        self.last_utc_message_ns > 0
            && now >= self.last_utc_message_ns
            && now - self.last_utc_message_ns <= self.reference_policy.gps_message_timeout_ns
    }
    pub fn raw_pps_locked(&self, now: u64) -> bool {
        self.samples > 0
            && self.utc_anchor_valid
            && self.servo.valid
            && self.phase_ns.abs() < 1_000_000
            && self.pps_present(now)
            && self.gps_message_fresh(now)
            && timing::edge_fresh(now, self.last_paired_utc_message_ns, self.reference_policy.gps_message_timeout_ns)
    }
    pub fn pps_epoch(&self) -> Option<i64> {
        if !self.raw_epoch_known || self.last_fix_pps == 0 || self.last_pps < self.last_fix_pps {
            return None;
        }
        Some(self.raw_epoch)
    }
    pub fn pps_period_ns(&self) -> u32 {
        self.servo.period_ns as u32
    }

    pub fn rtc_calendar_write_epoch(
        &self,
        request: crate::rtc::CalendarWrite,
        now: u64,
    ) -> Option<i64> {
        use crate::rtc::{CalendarWrite, PPS_CALENDAR_WRITE_WINDOW_NS};
        match request {
            CalendarWrite::Pps { after_ns, epoch } => (self.gps_locked(now)
                && self.trusted_pps > after_ns
                && self.trusted_epoch == epoch
                && timing::edge_fresh(now, self.trusted_pps, PPS_CALENDAR_WRITE_WINDOW_NS))
            .then_some(epoch),
            CalendarWrite::Coarse { epoch } => (!self.gps_locked(now)
                && self.gps_calendar.valid
                && self.gps_calendar.epoch == epoch
                && timing::edge_fresh(now, self.gps_calendar.sampled_ns, 900_000_000))
            .then_some(epoch),
        }
    }

    /// Project an RTC capture against the published raw PPS and baseline rate.
    pub fn rtc_trim_reference(
        &self,
        capture_ns: u64,
        observed_ns: u64,
    ) -> Option<crate::trim32k::Reference> {
        if !self.gps_locked(observed_ns)
            || self.trim_pps_intervals < 60
            || !timing::edge_fresh(observed_ns, self.trusted_pps, self.reference_policy.pps_timeout_ns)
            || capture_ns > observed_ns
        {
            return None;
        }
        let bound =
            self.gps_uncertainty_ns(observed_ns + self.trusted_pps.saturating_sub(capture_ns));
        if bound > 1_000_000 {
            return None;
        }
        let elapsed = capture_ns as i64 - self.trusted_pps as i64;
        let period = i64::from(self.trusted_baseline_period);
        let fraction = (elapsed * NS + elapsed.signum() * (period / 2)) / period;
        Some(crate::trim32k::Reference {
            utc_ns: self.trusted_epoch * NS + fraction,
            bound_ns: bound,
            pps_ns: self.trusted_pps,
            generation: self.trim_pps_generation,
        })
    }

    /// Both polarities are observed, as in C. Discovery selects one consistent
    /// edge within 450 ms of UTC PPS; the other polarity never advances epoch.
    pub fn rtc_edge_level(&mut self, now: u64, high: bool) {
        self.rtc_observed(now);
        if self.rtc_polarity.is_some_and(|p| p != high) {
            return;
        }
        // Never map two SQW seconds to one PPS label during its 1.5 s freshness
        // grace. A missing PPS must coast the RTC epoch, not repeat its second.
        let settled = self.gps_locked(now)
            && self.pps_timing_ticks >= 60
            && self.last_pps != self.rtc_last_reference_pps;
        let mut phase = None;
        if settled {
            let pps = self.last_pps;
            if !self.pps_present(now) {
                return;
            }
            let mut raw = (now - pps) as i64;
            if raw > 500_000_000 {
                raw -= NS;
            }
            let scaled = (raw as f64 * 1e9 / self.pps_period_ns() as f64) as i64;
            if self.rtc_polarity.is_none() && scaled.abs() > 450_000_000 {
                return;
            }
            self.rtc_phase_error_ns = scaled;
            if self.rtc_phase.observe(scaled) {
                self.rtc_bad_phase = 0;
                self.rtc_polarity = Some(high);
                phase = Some(scaled);
            } else {
                self.rtc_phase_reject_total = self.rtc_phase_reject_total.saturating_add(1);
                self.rtc_last_reject = if scaled.unsigned_abs() > 450_000_000 {
                    RtcReject::PhaseRange
                } else {
                    RtcReject::PhaseOutlier
                };
                self.rtc_bad_phase = self.rtc_bad_phase.saturating_add(1);
                if self.rtc_bad_phase >= 3 {
                    self.invalidate_rtc();
                }
                return;
            }
        } else if self.rtc_polarity.is_none() || !self.rtc_phase.qualified {
            return;
        }
        if self.rtc_mono > 0 {
            let period = now.saturating_sub(self.rtc_mono);
            if !(995_000_000..=1_005_000_000).contains(&period) {
                self.rtc_last_reject = RtcReject::SqwPeriod;
                self.invalidate_rtc();
                return;
            }
            self.rtc_period_ns = if self.rtc_period_valid {
                (self.rtc_period_ns as i64 + ((period as i64 - self.rtc_period_ns as i64) >> 6))
                    as f64
            } else {
                period as f64
            };
            self.rtc_period_valid = true;
        }
        if let Some(phase_ns) = phase {
            self.rtc_last_reference_pps = self.last_pps;
            if self.rtc_last_gnss_ns > 0
                && now.saturating_sub(self.rtc_last_gnss_ns) > 2_500_000_000
            {
                self.rtc_frequency = FrequencyFilter::new();
            }
            self.rtc_last_gnss_ns = now;
            self.rtc_frequency
                .observe_at_interval(now, phase_ns, self.rtc_frequency_interval_ns);
            self.rtc_epoch =
                self.pps_epoch().unwrap_or(self.previous_epoch) + i64::from(phase_ns < 0);
            self.rtc_samples = self.rtc_phase.sample_count;
            self.rtc_jitter_ns = self.rtc_phase.jitter_ns as i64;
            if self.rtc_phase.qualified {
                self.rtc_holdover_frequency_valid = self.rtc_frequency.valid;
                self.rtc_reference_epoch = self.rtc_epoch;
                self.rtc_qualified_ns = now;
                self.rtc_phase_ns = self.rtc_phase.offset_ns;
                self.rtc_reference_error_ns = self.gps_uncertainty_ns(now);
                self.rtc_fast_ppm = if self.rtc_frequency.valid {
                    self.rtc_frequency.frequency_error_ppm
                } else {
                    0.
                };
                self.rtc_frequency_ppb = -self.rtc_fast_ppm * 1000.;
                self.rtc_uncertainty_ppm = 5.
                    + if self.rtc_frequency.valid {
                        self.rtc_frequency.uncertainty_ppm
                    } else {
                        0.
                    };
            }
        } else {
            self.rtc_epoch += 1;
        }
        self.rtc_mono = now;
        self.tick(now);
    }
    pub fn rtc_edge(&mut self, now: u64) {
        self.rtc_edge_level(now, true);
    }
    pub fn rtc_qualified(&self, now: u64) -> bool {
        self.rtc_phase.qualified
            && timing::edge_fresh(now, self.rtc_mono, self.reference_policy.sqw_timeout_ns)
    }
    /// Diagnostic RTC epoch; does not select or change the served UTC source.
    pub fn rtc_epoch_at(&self, now: u64) -> Option<i64> {
        if self.rtc_qualified(now) && self.rtc_period_ns > 0. && now >= self.rtc_mono {
            Some(self.rtc_epoch + ((now - self.rtc_mono) as f64 / self.rtc_period_ns) as i64)
        } else if self.rtc_calendar.valid
            && now >= self.rtc_calendar.sampled_ns
            && now - self.rtc_calendar.sampled_ns <= 2_000_000_000
        {
            Some(self.rtc_calendar.epoch)
        } else {
            None
        }
    }
    pub fn signal_32k_sample(&mut self, last_ns: u64, period_ns: f64, valid: bool) {
        self.signal_last_ns = last_ns;
        self.signal_period_ns = period_ns;
        self.signal_valid = valid;
    }

    fn observation(&self, now: u64) -> Observation {
        let rtc_cache = self.rtc_calendar.valid
            && now >= self.rtc_calendar.sampled_ns
            && now - self.rtc_calendar.sampled_ns <= 2_000_000_000;
        let coarse = if rtc_cache {
            self.rtc_calendar
        } else {
            self.gps_calendar
        };
        let mut period = self.rtc_period_ns;
        if self.signal_valid
            && timing::edge_fresh(now, self.signal_last_ns, 2_500_000_000)
            && (self.signal_period_ns - period).abs() < 10_000.
        {
            period = self.signal_period_ns;
        }
        Observation {
            now_ns: now,
            pps_ns: self.trusted_pps,
            pps_timeout_ns: self.reference_policy.pps_timeout_ns,
            pps_epoch_s: self.trusted_epoch,
            pps_period_ns: self.trusted_period,
            rtc_valid: self.rtc_phase.qualified,
            rtc_edge_ns: self.rtc_mono,
            rtc_timeout_ns: self.reference_policy.sqw_timeout_ns,
            rtc_qualified_ns: self.rtc_qualified_ns,
            rtc_epoch_s: self.rtc_epoch,
            rtc_phase_ns: self.rtc_phase_ns,
            rtc_period_ns: period as u32,
            rtc_jitter_ns: self.rtc_phase.jitter_ns,
            rtc_reference_error_ns: self.rtc_reference_error_ns,
            rtc_fast_ppm: self.rtc_fast_ppm,
            rtc_uncertainty_ppm: self.rtc_uncertainty_ppm,
            coarse_valid: coarse.valid,
            coarse_rtc: rtc_cache,
            coarse_epoch_s: coarse.epoch,
        }
    }
    pub fn tick(&mut self, now: u64) {
        if self.message_phase.samples > 0
            && ((self.last_pps > 0 && now.saturating_sub(self.last_pps) > self.reference_policy.pps_timeout_ns)
                || (self.last_paired_utc_message_ns > 0
                    && now.saturating_sub(self.last_paired_utc_message_ns) > self.reference_policy.gps_message_timeout_ns))
        {
            // Received UTC may still be valid for calendar fallback. It must not
            // renew precision lock unless its label was accepted for a PPS.
            self.message_phase.reset();
            self.utc_anchor_valid = false;
            self.recovery = Recovery::default();
            self.reset_regression();
        }
        // Signal presence follows physical edges of either polarity, as in C.
        // An outlier is still an observed edge, although it cannot refresh the
        // accepted mapping used by rtc_qualified()/UTC source selection.
        if self.rtc_last_observed_ns > 0
            && now >= self.rtc_last_observed_ns
            && now - self.rtc_last_observed_ns >= self.reference_policy.sqw_timeout_ns
        {
            self.rtc_last_reject = RtcReject::SqwTimeout;
            self.rtc_last_observed_ns = 0;
            self.invalidate_rtc();
        }
        let observation = self.observation(now);
        let mut selected = timing::select_with_policy(
            &observation,
            &mut self.holdover,
            &mut self.continuity,
            self.holdover_policy,
        );
        // Commit the previous served segment first. Independent GPIO and PIO
        // notifications can arrive in either order: don't replace a bounded
        // reference with an edge whose physical bound has not arrived yet.
        if let Some(pending) = self.pending_pps {
            if pending.edge_ns != self.last_pps || !self.recovery.locked {
                self.pending_pps = None;
            } else if now >= pending.edge_ns
                && self.raw_pps_locked(now)
                && (!self.physical_bounds_required
                    || uncertainty::placement(pending.edge_ns, &self.pps_brackets).valid)
            {
                self.trusted_pps = pending.edge_ns;
                self.trusted_epoch = pending.epoch_s;
                self.trusted_period = pending.period_ns;
                self.trusted_baseline_period = pending.baseline_period_ns;
                if self.regression_monitor {
                    self.train_regression(pending.edge_ns);
                }
                self.pending_pps = None;
                selected = timing::select_with_policy(
                    &self.observation(now),
                    &mut self.holdover,
                    &mut self.continuity,
                    self.holdover_policy,
                );
            } else if now.saturating_sub(pending.edge_ns) >= self.reference_policy.pps_timeout_ns {
                self.pending_pps = None;
            }
        }
        self.holdover_since = self.holdover.start_ns;
        self.holdover_started = self.holdover.active;
        if selected.quality != self.previous_quality {
            self.source_changes = self.source_changes.saturating_add(1);
            self.previous_quality = selected.quality;
        }
    }
    pub fn selected(&self, now: u64) -> SelectedTime {
        self.selection_state(now).0
    }
    fn selection_state(&self, now: u64) -> (SelectedTime, Holdover, Continuity) {
        let mut h = self.holdover;
        let mut c = self.continuity;
        let selected = timing::select_with_policy(
            &self.observation(now),
            &mut h,
            &mut c,
            self.holdover_policy,
        );
        (selected, h, c)
    }
    pub fn stratum(&self, now: u64) -> u8 {
        if self.uncertainty_ns(now) == u64::MAX {
            16
        } else {
            self.selected(now).quality.stratum()
        }
    }
    pub fn utc_ns(&self, now: u64) -> Option<i64> {
        self.selected(now).ns()
    }
    pub fn source_quality(&self, now: u64) -> Quality {
        self.selected(now).quality
    }
    /// NTP references identify the last trusted integer source epoch. They
    /// are not historical samples of the currently slewed clock segment.
    pub fn reference_epoch(&self, quality: Quality) -> Option<i64> {
        match quality {
            Quality::Pps => Some(self.trusted_epoch),
            Quality::RtcSqw => Some(self.rtc_reference_epoch),
            _ => None,
        }
    }
    fn gps_uncertainty_ns(&self, now: u64) -> u64 {
        let p = uncertainty::placement(self.trusted_pps, &self.pps_brackets);
        let bound = if self.physical_bounds_required {
            p.bound_ns
        } else {
            100_000
        };
        uncertainty::pps(
            now.saturating_sub(self.trusted_pps),
            bound,
            self.servo.jitter_rms_ns(),
            self.servo.mad_ns(),
            self.servo.innovation_ns,
            self.servo.jitter_count,
            0,
        )
        .total_ns
    }
    pub fn pps_bracket(&mut self, low: u64, high: u64) {
        self.pps_bracket_at(low, high, high);
    }
    pub fn pps_bound_pending(&self) -> bool {
        self.pending_pps.is_some()
    }
    pub fn pps_bracket_at(&mut self, low: u64, high: u64, observed: u64) {
        self.pps_brackets[1] = self.pps_brackets[0];
        self.pps_brackets[0] = EdgeBracket {
            low_ns: low,
            high_ns: high,
        };
        self.tick(observed);
    }
    pub fn aging_target(&self, now: u64, current: i8) -> Option<i8> {
        self.aging_target_with_config(now, current, crate::aging::Config::DEFAULT)
    }
    pub fn aging_target_with_config(
        &self,
        now: u64,
        current: i8,
        config: crate::aging::Config,
    ) -> Option<i8> {
        let window = config.window_ns();
        if !config.enabled
            || !config.valid()
            || !self.gps_locked(now)
            || !self.rtc_phase.qualified
            || !self.rtc_frequency.valid
            || self.rtc_frequency.duration_ns < window
            || self.rtc_frequency.count < config.min_samples
            || !self.rtc_frequency.uncertainty_ppm.is_finite()
            || !(0.0..=config.max_uncertainty_ppm).contains(&self.rtc_frequency.uncertainty_ppm)
            || !self.rtc_frequency.frequency_error_ppm.is_finite()
            || now < self.rtc_last_gnss_ns
            || now - self.rtc_last_gnss_ns >= 1_500_000_000
            || now < self.last_aging_adjust_ns
            || now.saturating_sub(self.last_aging_adjust_ns) < window
            || self.rtc_frequency.frequency_error_ppm.abs()
                < 3. * self.rtc_frequency.uncertainty_ppm
        {
            return None;
        }
        let fast = self.rtc_frequency.frequency_error_ppm * if config.invert { -1. } else { 1. };
        let delta = timing::aging_delta(fast, config.ppm_per_lsb, config.max_step, current);
        (delta != 0).then_some((current as i32 + delta) as i8)
    }
    pub fn calibration_status(
        &self,
        now: u64,
        config: crate::aging::Config,
        conversion_pending: bool,
        conversion_failed: bool,
    ) -> &'static str {
        if !config.enabled {
            "Disabled"
        } else if !config.valid() {
            "Invalid configuration"
        } else if conversion_failed {
            "Paused / conversion fault"
        } else if conversion_pending {
            "Applying trim"
        } else if !self.gps_locked(now)
            || now < self.rtc_last_gnss_ns
            || now - self.rtc_last_gnss_ns >= 1_500_000_000
        {
            "Paused / no GPS reference"
        } else if !self.rtc_phase.qualified
            || !self.rtc_frequency.valid
            || self.rtc_frequency.duration_ns < config.window_ns()
            || self.rtc_frequency.count < config.min_samples
        {
            "Learning"
        } else if !self.rtc_frequency.frequency_error_ppm.is_finite()
            || !self.rtc_frequency.uncertainty_ppm.is_finite()
            || !(0.0..=config.max_uncertainty_ppm).contains(&self.rtc_frequency.uncertainty_ppm)
        {
            "Learning / uncertainty"
        } else if now < self.last_aging_adjust_ns
            || now.saturating_sub(self.last_aging_adjust_ns) < config.window_ns()
        {
            "Waiting / trim interval"
        } else {
            "Qualified"
        }
    }
    pub fn aging_applied(&mut self, now: u64) {
        self.last_aging_adjust_ns = now;
        self.invalidate_rtc();
    }
    pub fn uncertainty_ns(&self, now: u64) -> u64 {
        self.uncertainty_detail(now).total_ns
    }
    pub fn uncertainty_detail(&self, now: u64) -> Uncertainty {
        let (selected, h, c) = self.selection_state(now);
        let mut result = match selected.quality {
            Quality::Pps => {
                let p = uncertainty::placement(self.trusted_pps, &self.pps_brackets);
                let mut u = uncertainty::pps(
                    now.saturating_sub(self.trusted_pps),
                    if self.physical_bounds_required {
                        p.bound_ns
                    } else {
                        100_000
                    },
                    self.servo.jitter_rms_ns(),
                    self.servo.mad_ns(),
                    self.servo.innovation_ns,
                    self.servo.jitter_count,
                    c.residual_ns,
                );
                u.placement_window_ns = p.window_ns;
                u.placement_offset_ns = p.offset_ns;
                u.placement_valid = p.valid;
                let departure = self.trusted_period.abs_diff(self.trusted_baseline_period);
                if departure != 0 {
                    let extra_rate = NS as f64 * f64::from(departure)
                        / (f64::from(self.trusted_period)
                            * f64::from(self.trusted_baseline_period));
                    let extra = libm::ceil(u.age_ns as f64 * extra_rate) as u64 + 1;
                    u.growth_ns = u.growth_ns.saturating_add(extra);
                    u.total_ns = u.total_ns.saturating_add(extra);
                    u.frequency_uncertainty_ppm += extra_rate * 1e6;
                }
                u
            }
            Quality::RtcSqw => Uncertainty {
                age_ns: now.saturating_sub(h.start_ns),
                capture_ns: h.initial_error_ns,
                margin_ns: self.holdover_policy.margin_ns,
                growth_ns: h
                    .error_with_margin(now, self.holdover_policy.margin_ns)
                    .saturating_sub(
                        h.initial_error_ns
                            .saturating_add(self.holdover_policy.margin_ns),
                    ),
                slew_ns: c.residual_ns.unsigned_abs(),
                total_ns: h
                    .error_with_margin(now, self.holdover_policy.margin_ns)
                    .saturating_add(c.residual_ns.unsigned_abs()),
                frequency_uncertainty_ppm: h.frequency_uncertainty_ppm,
                ..Default::default()
            },
            Quality::CoarseGps => uncertainty::coarse(
                now.saturating_sub(self.gps_calendar.sampled_ns),
                self.gps_calendar.valid,
                c.residual_ns,
            ),
            Quality::CoarseRtc => {
                let mut u = uncertainty::coarse(
                    now.saturating_sub(self.rtc_calendar.sampled_ns),
                    self.rtc_calendar.valid,
                    c.residual_ns,
                );
                if h.active {
                    let expired = h
                        .error_with_margin(now, self.holdover_policy.margin_ns)
                        .saturating_add(u.slew_ns);
                    if expired > u.total_ns {
                        u.capture_ns = expired - u.total_ns;
                        u.total_ns = expired;
                    }
                }
                u
            }
            Quality::None => Uncertainty {
                total_ns: u64::MAX,
                ..Default::default()
            },
        };
        // Historical RX timestamps cannot mutate live continuity state. Allow
        // for an unknown earlier slew direction, bounded by +/-500 ppm in C.
        if self.continuity.initialized && self.continuity.counter_ns > now {
            let readback = self.continuity.counter_ns - now;
            let history_error = libm::ceil(readback as f64 * 0.001) as u64;
            result.slew_ns = result.slew_ns.saturating_add(history_error);
            result.total_ns = result.total_ns.saturating_add(history_error);
        }
        result
    }
}

/// PIO counter math shared by firmware and host regression tests.
pub fn pio_first(current: u32, start_ns: u64, observed_ns: u64) -> Option<(u64, u64)> {
    let age = observed_ns.checked_sub(start_ns)?;
    let estimated = age / 10;
    let mut clocks = 2 + 2 * (u32::MAX - current) as u64;
    const WRAP: u64 = 8_589_934_593;
    if estimated > clocks {
        clocks += ((estimated - clocks + WRAP / 2) / WRAP) * WRAP;
    }
    let timestamp = start_ns.checked_add(clocks.checked_mul(10)?)?;
    if timestamp > observed_ns + 10_000 || observed_ns.saturating_sub(timestamp) > 1_500_000_000 {
        return None;
    }
    Some((timestamp, 0))
}

pub fn pio_elapsed(previous: u32, current: u32) -> u64 {
    (2 * previous.wrapping_sub(current) as u64 + 6 + u64::from(current > previous)) * 10
}
