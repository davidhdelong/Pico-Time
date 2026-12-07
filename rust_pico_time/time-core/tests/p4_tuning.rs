use pico_time_core::{aging::Config, clock::Clock, frequency_learning::Learner, trim32k::Trim32k};

const SECOND: u64 = 1_000_000_000;

#[test]
fn bounded_trim_waits_six_hours_resets_and_takes_one_step() {
    let mut trim = Trim32k::new();
    let config = Config::DEFAULT;
    let utc = 1_790_000_000_000_000_000i64;
    let observe = |trim: &mut Trim32k, second: u32, drift_ns: i64, bound: u64| {
        let elapsed = u64::from(second) * SECOND;
        trim.observe(
            u32::MAX.wrapping_sub(200).wrapping_add(second),
            SECOND + elapsed,
            utc + elapsed as i64 + i64::from(second) * drift_ns,
            bound,
            config,
        );
        trim.status(SECOND + elapsed, -3, config)
    };
    for second in 0..21_600 {
        assert_eq!(observe(&mut trim, second, 300, 130_000).candidate, None);
    }
    // Positive phase slope means the RTC is slow.
    let status = observe(&mut trim, 21_740, 300, 130_000);
    assert_eq!(status.candidate, None, "a gap must discard the fit");
    for second in 21_741..43_500 {
        observe(&mut trim, second, 300, 130_000);
    }
    let status = observe(&mut trim, 43_500, 300, 130_000);
    assert!(status.ready && (status.ppm.unwrap() + 0.3).abs() < 0.001);
    assert!((0.01..0.05).contains(&status.uncertainty_ppm));
    assert_eq!(status.candidate, Some(-4));
    trim.reset(pico_time_core::trim32k::ResetReason::TrimChanged);
    for second in 0..22_000 {
        observe(&mut trim, second, 70, 130_000);
    }
    let status = observe(&mut trim, 22_000, 70, 130_000);
    assert!(status.ready);
    assert_eq!(
        status.candidate, None,
        "the lower error bound is within half an LSB"
    );
    assert!(!trim.status(22_004 * SECOND, -3, config).ready);
}

#[test]
fn prediction_is_causal_bounded_and_falls_back_on_a_large_miss() {
    let mut learner = Learner::new();
    let mut corrected = 0;
    for i in 0..400 {
        let period = learner.observe(SECOND, SECOND as i64 + 100, SECOND - 400);
        if learner.status().active {
            corrected += 1;
            assert!((SECOND - 400..=SECOND).contains(&u64::from(period)));
        }
        if i < 220 {
            assert!(!learner.status().active);
        }
    }
    assert!(corrected > 100 && learner.status().switches == 1);
    // A perfect baseline removes the statistical advantage.
    let mut last = learner.status().correction_ns;
    for _ in 0..100 {
        learner.observe(SECOND, SECOND as i64, SECOND - 400);
        let now = learner.status().correction_ns;
        assert!((now - last).abs() <= 25.);
        last = now;
    }
    assert!(!learner.status().active && last == 0.);
    for _ in 0..110 {
        learner.observe(SECOND, SECOND as i64 + 100, SECOND - 400);
    }
    assert!(learner.status().active && learner.status().correction_ns > 25.);
    assert_eq!(
        learner.observe(SECOND + 5000, SECOND as i64 + 5000, SECOND),
        SECOND as u32
    );
    assert_eq!(learner.status().guard_rejections, 1);
}

#[test]
fn released_rust_clock_publishes_only_valid_pps_and_rejects_training_across_gaps() {
    let mut c = Clock::new();
    let mut learner = Learner::new();
    for second in 1..=360 {
        let edge = second * SECOND;
        c.pulse_with_learning(edge, edge, &mut learner);
        assert!(c.fix(
            1_790_000_000 + second as i64,
            edge + 20_000_000,
            edge + 100_000_000
        ));
    }
    assert_eq!(c.stratum(360 * SECOND + 200_000_000), 1);
    assert!(learner.status().validation_samples >= 60);
    c.pulse_with_learning(363 * SECOND, 363 * SECOND, &mut learner);
    assert_eq!(learner.status().validation_samples, 0);
    assert!(!c.gps_locked(363 * SECOND));
}

#[test]
fn fractional_baseline_accumulates_sub_nanosecond_updates() {
    let mut clock = Clock::new();
    let mut learning = Learner::new();
    let mut edge = 0;
    for second in 1..=140 {
        edge += SECOND + u64::from(second > 120);
        clock.pulse_with_learning(edge, edge, &mut learning);
        assert!(clock.fix(
            1_790_000_000 + second,
            edge + 20_000_000,
            edge + 100_000_000
        ));
    }
    assert_eq!(clock.pps_period_ns(), 1_000_000_001);
}

#[test]
fn configured_gains_are_applied_and_retained_after_recovery() {
    let mut servo = pico_time_core::servo::Servo::new();
    servo.set_gains(2, 4);
    assert!(servo.update(SECOND));
    assert!(servo.update(SECOND + 16));
    assert_eq!(servo.period_ns, SECOND + 4);
    assert_eq!(servo.rate_ns_per_sec, 1);
    servo.recover();
    assert_eq!(servo.gains(), (2, 4));
}

#[test]
fn custom_holdover_policy_gates_stratum_and_uses_its_margin() {
    use pico_time_core::timing::{
        select_with_policy, Continuity, Holdover, HoldoverPolicy, Observation, Quality,
    };
    let sample = Observation {
        now_ns: 3 * SECOND,
        rtc_valid: true,
        rtc_edge_ns: 3 * SECOND - 1000,
        rtc_timeout_ns: SECOND,
        rtc_qualified_ns: SECOND,
        rtc_epoch_s: 1_790_000_000,
        rtc_period_ns: SECOND as u32,
        rtc_reference_error_ns: 10_000,
        rtc_uncertainty_ppm: 5.,
        ..Default::default()
    };
    let select = |policy| {
        let mut holdover = Holdover::default();
        let mut continuity = Continuity::default();
        let time = select_with_policy(&sample, &mut holdover, &mut continuity, policy);
        (
            time.quality,
            holdover.error_with_margin(sample.now_ns, policy.margin_ns),
        )
    };
    let policy = HoldoverPolicy {
        max_seconds: 3,
        max_error_ns: 30_000,
        margin_ns: 1000,
    };
    assert_eq!(select(policy), (Quality::RtcSqw, 21_000));
    assert_eq!(
        select(HoldoverPolicy {
            max_seconds: 2,
            ..policy
        })
        .0,
        Quality::CoarseRtc
    );
    assert_eq!(
        select(HoldoverPolicy {
            max_error_ns: 20_999,
            ..policy
        })
        .0,
        Quality::CoarseRtc
    );
}

#[test]
fn rate_step_reacquires_without_accepting_a_single_outlier() {
    let mut clock = Clock::new();
    let mut learning = Learner::new();
    let mut edge = 0;
    for second in 1..=155 {
        let interval = match second {
            121 => SECOND + 80_000,
            122 => SECOND - 80_000,
            133.. => SECOND + 80_000,
            _ => SECOND,
        };
        edge += interval;
        clock.pulse_with_learning(edge, edge, &mut learning);
        assert!(clock.fix(
            1_790_000_000 + second,
            edge + 20_000_000,
            edge + 100_000_000
        ));
        if second == 122 || second == 134 {
            assert_eq!(clock.pps_period_ns(), SECOND as u32);
        }
    }
    assert_eq!(clock.pps_period_ns(), (SECOND + 80_000) as u32);
    assert!(clock.gps_locked(edge + 100_000_000));
}

#[test]
fn deferred_calendar_write_requires_the_intended_new_pps() {
    use pico_time_core::rtc::CalendarWrite;
    let mut clock = Clock::new();
    for i in 1..=120 {
        clock.pulse(i * SECOND);
        assert!(clock.fix(
            1_790_000_000 + i as i64,
            i * SECOND + 20_000_000,
            i * SECOND + 100_000_000
        ));
    }
    let request = CalendarWrite::Pps {
        after_ns: 120 * SECOND,
        epoch: 1_790_000_121,
    };
    assert_eq!(clock.rtc_calendar_write_epoch(request, 121 * SECOND), None);
    clock.pulse(121 * SECOND);
    assert_eq!(
        clock.rtc_calendar_write_epoch(request, 121 * SECOND + 1_000_000),
        Some(1_790_000_121)
    );
    let wrong_epoch = CalendarWrite::Pps {
        after_ns: 120 * SECOND,
        epoch: 1_790_000_122,
    };
    assert_eq!(
        clock.rtc_calendar_write_epoch(wrong_epoch, 121 * SECOND + 1_000_000),
        None
    );
    assert_eq!(
        clock.rtc_calendar_write_epoch(request, 121 * SECOND + 26_000_000),
        None
    );
    clock.capture_fault();
    assert_eq!(
        clock.rtc_calendar_write_epoch(request, 121 * SECOND + 2_000_000),
        None
    );
}

#[test]
fn longer_trim_window_survives_an_isolated_unbounded_report() {
    use pico_time_core::trim32k::ResetReason;
    let mut fit = Trim32k::new();
    let config = Config {
        window_seconds: 28_800,
        ..Config::DEFAULT
    };
    for i in 1..=43_200 {
        if i == 20_000 {
            fit.skip_report();
            continue;
        }
        fit.observe(
            i as u32,
            i * SECOND,
            1_790_000_000_000_000_000 + i as i64 * (SECOND as i64 + 300),
            120_000,
            config,
        );
    }
    let state = fit.status(43_200 * SECOND, 0, config);
    assert!(state.seconds >= 28_800);
    assert_eq!(state.candidate, Some(-1));
    assert_eq!(state.skipped_reports, 1);
    assert_eq!(state.resets, 0);
    fit.observe(
        43_204,
        43_204 * SECOND,
        1_790_000_000_000_000_000 + 43_204 * (SECOND as i64 + 300),
        120_000,
        config,
    );
    let state = fit.status(43_204 * SECOND, 0, config);
    assert_eq!(state.resets, 1);
    assert_eq!(state.last_reset, ResetReason::CaptureGap);
    assert!(!state.ready);
}

#[test]
fn trim_pauses_and_resumes_only_on_a_continuous_reference() {
    use pico_time_core::trim32k::{Reference, ResetReason};
    let mut fit = Trim32k::new();
    let config = Config::DEFAULT;
    let report = |fit: &mut Trim32k, second: u64, reference: Option<(u32, i64)>| {
        let capture = second * SECOND;
        let sample = reference.map(|(generation, utc_step)| {
            (Reference {
                utc_ns: 1_790_000_000_000_000_000 + second as i64 * (SECOND as i64 + 300)
                    + utc_step,
                bound_ns: 100_000,
                pps_ns: capture - 100_000,
                generation,
            }, 30_000)
        });
        fit.report(second as u32, capture, sample, config);
        fit.status(capture, 0, config)
    };
    for second in 1..=22_000 {
        report(&mut fit, second, Some((0, 0)));
    }
    for second in 22_001..22_009 {
        let status = report(&mut fit, second, None);
        assert_eq!(status.candidate, None);
        assert_eq!(status.resets, 0);
    }
    let resumed = report(&mut fit, 22_009, Some((0, 0)));
    assert_eq!(resumed.candidate, Some(-1));
    assert_eq!(resumed.resets, 0);
    let step = report(&mut fit, 22_010, Some((0, SECOND as i64)));
    assert_eq!(step.last_reset, ResetReason::UtcDiscontinuity);
    assert_eq!(step.samples, 1);
    let changed = report(&mut fit, 22_011, Some((1, SECOND as i64)));
    assert_eq!(changed.last_reset, ResetReason::GpsReference);
    assert_eq!(changed.samples, 1);
    let gap = report(&mut fit, 22_013, Some((1, SECOND as i64)));
    assert_eq!(gap.last_reset, ResetReason::CaptureGap);
    assert_eq!(gap.samples, 1);
    for second in 22_014..=22_025 {
        report(&mut fit, second, None);
    }
    assert_eq!(
        fit.status(22_025 * SECOND, 0, config).last_reset,
        ResetReason::GpsReference
    );
    assert_eq!(fit.status(22_025 * SECOND, 0, config).samples, 0);
}

#[test]
fn serial_reacquisition_keeps_the_trim_pps_segment() {
    let mut clock = Clock::new();
    let edge = |clock: &mut Clock, second: u64| {
        let pps = second * SECOND;
        clock.pulse(pps);
        clock.fix(1_790_000_000 + second as i64, pps + 20_000_000, pps + 30_000_000);
        clock.rtc_trim_reference(pps + 100_000_000, pps + 100_100_000)
    };
    let mut before = None;
    for second in 1..=100 {
        before = edge(&mut clock, second);
    }
    let before = before.expect("trim reference has settled");
    clock.message_fault();
    assert!(clock.rtc_trim_reference(100 * SECOND + 200_000_000, 100 * SECOND + 200_100_000).is_none());
    let after = (101..=111)
        .find_map(|second| edge(&mut clock, second))
        .expect("short serial interruption reacquires before the trim pause expires");
    assert_eq!(before.generation, after.generation);
    assert_eq!(after.utc_ns - before.utc_ns, (after.pps_ns - before.pps_ns) as i64);
    clock.capture_fault();
    assert!(clock.rtc_trim_reference(111 * SECOND, 111 * SECOND).is_none());
    let restarted = (112..=210)
        .find_map(|second| edge(&mut clock, second))
        .expect("new capture segment settles");
    assert_ne!(before.generation, restarted.generation);
}
