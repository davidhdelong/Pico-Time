use pico_time_core::{clock::Clock, pps_regression::Regression};

unsafe extern "C" {
    fn p4_regression_observe(reference: *mut Regression, edge: u64) -> bool;
}

#[test]
fn rolling_fit_matches_p4_over_jitter_drift_pruning_and_a_gap() {
    let mut pico = Regression::new();
    let mut p4 = Regression::new();
    let mut edge = u64::MAX / 2;
    for pulse in 0..290 {
        let rate = if pulse < 91 { 9_500 } else { -20_000 };
        let jitter = (pulse * 67 % 11 - 5) * 61;
        edge += (1_000_000_000 + rate + jitter) as u64;
        if pulse == 170 {
            edge += 1_000_000_000;
        }
        let result = pico.observe(edge);
        let expected = unsafe { p4_regression_observe(&mut p4, edge) };
        assert_eq!(result, expected.then_some(p4.period_ns), "pulse {pulse}");
        assert_eq!(pico.count, p4.count);
        assert_eq!(pico.prunes, p4.prunes);
        if expected {
            assert!((pico.rate_sigma_ppb - p4.rate_sigma_ppb).abs() < 1e-9);
            assert!((pico.residual_sigma_ns - p4.residual_sigma_ns).abs() < 1e-9);
        }
    }
    assert!(pico.prunes > 0);
    assert_eq!(pico.count, 64);
}

#[test]
fn qualified_pico_fit_rejects_contamination_from_a_displaced_edge_and_reacquires() {
    let period = 1_000_015_000;
    let mut c = Clock::new();
    c.regression_monitor = true;
    c.physical_bounds_required = true;
    for second in 1..102 {
        let edge = second * period + if second == 80 { 7_000 } else { 0 };
        let before = c.regression.count;
        c.pulse_at(edge, edge + 2_000);
        assert_eq!(c.regression.count, before, "unproven edge {second}");
        c.pps_bracket_at(edge - 500, edge + 500, edge + 2_500);
        assert!(c.fix(
            1_790_000_000 + second as i64,
            edge + 50_000_000,
            edge + 55_000_000
        ));
        match second {
            79 | 101 => {
                assert!(c.regression.ready);
                assert_eq!(u64::from(c.regression.period_ns), period);
            }
            80 | 81 => {
                assert!(!c.regression.ready);
                assert!(c.regression_seeded);
                assert_eq!(u64::from(c.regression.period_ns), period);
            }
            _ => {}
        }
    }
    c.tick(104 * period);
    assert!(!c.regression.ready);
    assert!(!c.regression_seeded);
    assert_eq!(c.regression.count, 0);
}

#[test]
fn monitoring_does_not_change_authoritative_time_and_gnss_restart_keeps_rtc_holdover() {
    use pico_time_core::{frequency_learning::Learner, timing::Quality};

    let mut monitored = Clock::new();
    monitored.regression_monitor = true;
    let mut baseline = Clock::new();
    let mut monitored_learning = Learner::new();
    let mut baseline_learning = Learner::new();
    for s in 1..=200 {
        let edge = s * 1_000_012_500 + if s == 101 { 8_000 } else { 0 };
        let epoch = 1_790_000_000 + s as i64;
        for (clock, learner) in [
            (&mut monitored, &mut monitored_learning),
            (&mut baseline, &mut baseline_learning),
        ] {
            clock.pulse_with_learning(edge, edge + 1_000, learner);
            assert!(clock.fix(epoch, edge + 50_000_000, edge + 55_000_000));
            // Model an independent DS3231 SQW. A GNSS restart must not erase it.
            clock.rtc_edge(s * 1_000_012_500 + 300_000_000);
        }
        let now = edge + 500_000_000;
        assert_eq!(monitored.utc_ns(now), baseline.utc_ns(now));
        assert_eq!(monitored.uncertainty_ns(now), baseline.uncertainty_ns(now));
        assert_eq!(monitored.pps_period_ns(), baseline.pps_period_ns());
        assert_eq!(monitored.stratum(now), baseline.stratum(now));
    }
    let now = 200 * 1_000_012_500 + 500_000_000;
    assert_eq!(monitored.source_quality(now), Quality::Pps);
    assert!(monitored.regression.ready);
    assert!(monitored.rtc_qualified(now));
    let rejected = monitored.rejected;
    let utc_before = monitored.utc_ns(now).unwrap();
    monitored.gnss_reconfigured(now);
    assert_eq!(monitored.rejected, rejected);
    assert!(monitored.pps_present(now));
    assert!(!monitored.gps_locked(now));
    assert!(monitored.rtc_qualified(now));
    assert_eq!(monitored.source_quality(now), Quality::RtcSqw);
    assert_eq!(monitored.stratum(now), 2);
    assert_eq!(monitored.utc_ns(now), Some(utc_before));
    for s in 201..=230 {
        let edge = s * 1_000_012_500;
        monitored.pulse_with_learning(edge, edge + 1_000, &mut monitored_learning);
        assert!(monitored.fix(
            1_790_000_000 + s as i64,
            edge + 50_000_000,
            edge + 55_000_000
        ));
        monitored.rtc_edge(edge + 300_000_000);
    }
    assert_eq!(monitored.stratum(230 * 1_000_012_500 + 500_000_000), 1);
    assert!(monitored.regression.ready);
}
