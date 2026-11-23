use pico_time_core::calendar_drift::{CalendarDrift, Estimator};
unsafe extern "C" {
    fn calendar_reference_reset();
    fn calendar_reference_step(epoch: i64, sample: f64, slope: *mut f64) -> bool;
}

#[test]
fn regression_matches_actual_c_helpers_for_irregular_quantized_readings() {
    let mut rust = Estimator::new();
    unsafe {
        calendar_reference_reset();
    }
    let mut time = 1_790_000_000;
    for n in 0..30_000i64 {
        time += 600 + n % 31;
        let sample = ((n / 500) - (n / 700)) as f64 * 1_000_000.;
        rust.observe(time, sample);
        let mut slope = 0.;
        let valid = unsafe { calendar_reference_step(time, sample, &mut slope) };
        assert_eq!(rust.slope_us_per_sec().is_some(), valid);
        if valid {
            assert!((rust.slope_us_per_sec().unwrap() - slope).abs() < 1e-10);
        }
    }
}

#[test]
fn duplicate_epochs_and_unlearned_drift_are_not_divided_by_zero() {
    let mut e = Estimator::new();
    assert_eq!(e.us_per_day_x10(), 0);
    e.observe(100, 0.);
    e.observe(100, 1.);
    assert!(e.slope_us_per_sec().is_none());
    e.observe(101, f64::NAN);
    assert!(e.slope_us_per_sec().is_none());
}

#[test]
fn calendar_learning_uses_c_cadence_and_excludes_write_sized_errors() {
    let mut d = CalendarDrift::new();
    d.observe(100, 95, 0);
    d.observe(100, 100, 0);
    d.observe(200, 199, 100_000_000_000); // too soon for the one-hour interval
    assert!(d.estimator.slope_us_per_sec().is_none());
    d.observe(3700, 3699, 3_600_000_000_000);
    assert_eq!(d.estimator.slope_us_per_sec(), Some(1_000_000. / 3600.));
    let mut d = CalendarDrift::new();
    d.observe(100, 98, 0);
    d.observe(700, 697, 600_000_000_000);
    assert_eq!(d.estimator.slope_us_per_sec(), Some(1_000_000. / 600.));
}

#[test]
fn drift_sign_scale_and_integer_saturation_match_c() {
    for (delta, expected) in [
        (1., 864_000),
        (-1., -864_000),
        (1e20, i32::MAX as i64),
        (-1e20, i32::MIN as i64),
    ] {
        let mut e = Estimator::new();
        e.observe(100, 0.);
        e.observe(101, delta);
        assert_eq!(e.us_per_day_x10() as i64, expected);
    }
}
