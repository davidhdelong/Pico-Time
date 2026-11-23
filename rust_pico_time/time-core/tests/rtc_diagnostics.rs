use pico_time_core::{
    clock::{Clock, RtcReject},
    timing::{FrequencyFilter, Quality},
};

fn acquired(seconds: u64) -> Clock {
    let mut c = Clock::new();
    for n in 1..=seconds {
        let p = n * 1_000_000_000;
        c.pulse(p);
        assert!(c.fix(1_790_000_000 + n as i64, p + 50_000_000, p + 55_000_000));
        c.rtc_edge(p + 300_000_000);
    }
    assert!(c.rtc_qualified(seconds * 1_000_000_000 + 400_000_000));
    c
}

#[test]
fn three_phase_outliers_keep_raw_phase_and_lifetime_rejects_after_mapping_reset() {
    let mut c = acquired(120);
    for n in 121..=123 {
        let p = n * 1_000_000_000;
        c.pulse(p);
        assert!(c.fix(1_790_000_000 + n as i64, p + 50_000_000, p + 55_000_000));
        c.rtc_edge(p + 310_000_000);
    }
    let d = c.rtc_diagnostics();
    assert_eq!(d.phase_error_ns, 310_000_000);
    assert_eq!(d.phase_rejects, 3);
    assert_eq!(d.last_reject, RtcReject::PhaseOutlier);
    assert!(!d.phase_known);
    assert_eq!(c.rtc_phase.reject_count, 0);
    assert!(!c.rtc_qualified(123_400_000_000));
}

#[test]
fn sqw_period_timeout_and_capture_fault_are_distinct_without_inventing_phase_rejects() {
    let mut c = acquired(120);
    c.rtc_edge(121_306_000_000);
    assert_eq!(c.rtc_diagnostics().last_reject, RtcReject::SqwPeriod);
    assert_eq!(c.rtc_diagnostics().phase_rejects, 0);
    let mut c = acquired(120);
    c.tick(122_800_000_000);
    assert_eq!(c.rtc_diagnostics().last_reject, RtcReject::SqwTimeout);
    c.rtc_capture_fault();
    assert_eq!(c.rtc_diagnostics().last_reject, RtcReject::SqwCapture);
    assert_eq!(c.rtc_diagnostics().phase_rejects, 0);
}

#[test]
fn calendar_validity_and_rejection_history_are_independent_of_gps_loss() {
    let mut c = acquired(120);
    c.rtc_calendar_sample(Some(1_790_000_120), 120_400_000_000);
    assert!(c.rtc_diagnostics().calendar_valid);
    c.capture_fault();
    assert!(c.rtc_diagnostics().calendar_valid);
    c.rtc_calendar_sample(None, 120_500_000_000);
    assert!(!c.rtc_diagnostics().calendar_valid);
}

#[test]
fn opposite_edges_prove_signal_presence_without_refreshing_a_stale_utc_mapping() {
    let mut c = acquired(120);
    for n in 120..=124 {
        let at = n * 1_000_000_000 + 800_000_000;
        c.rtc_edge_level(at, false);
        c.tick(at);
    }
    assert_eq!(c.rtc_diagnostics().last_reject, RtcReject::None);
    assert!(c.rtc_phase.qualified); // learned phase retained while signal is present
    assert!(!c.rtc_qualified(124_900_000_000)); // no accepted second since 120.3
    assert_ne!(c.source_quality(124_900_000_000), Quality::RtcSqw);
    c.tick(127_300_000_000);
    assert_eq!(c.rtc_diagnostics().last_reject, RtcReject::SqwTimeout);
    assert!(!c.rtc_phase.qualified);
}

#[test]
fn holdover_reports_the_qualified_frequency_instead_of_a_reset_learning_filter() {
    let mut c = acquired(1000);
    assert!(c.rtc_frequency.valid);
    let learned = c.rtc_frequency_report();
    c.rtc_frequency = FrequencyFilter::new();
    c.rtc_edge(1_001_300_000_000);
    c.tick(1_002_400_000_000);
    assert_eq!(c.source_quality(1_002_400_000_000), Quality::RtcSqw);
    assert!(c.holdover.active);
    let report = c.rtc_frequency_report();
    assert!(report.0);
    assert_eq!(report.1, learned.1);
    assert_eq!(report.2, c.holdover.frequency_uncertainty_ppm);
}
