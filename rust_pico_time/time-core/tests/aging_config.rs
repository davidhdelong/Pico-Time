use pico_time_core::{aging::Config, clock::Clock, NS};
unsafe extern "C" {
    fn rtc_aging_delta(fast: f64, sensitivity: f64, max_step: u32, current: i32) -> i32;
}

fn learned() -> (Clock, u64) {
    let mut c = Clock::new();
    for n in 1..=1200u64 {
        let p = n * NS as u64;
        c.pulse(p);
        assert!(c.fix(1_790_000_000 + n as i64, p + 20_000_000, p + 100_000_000));
        c.rtc_edge(p + 180_000_000 - n * 100);
    }
    let now = 1200 * NS as u64 + 180_000_000 - 1200 * 100;
    assert!(c.rtc_frequency.valid && c.rtc_phase.qualified);
    (c, now)
}
fn profile() -> Config {
    Config {
        window_seconds: 600,
        ..Config::DEFAULT
    }
}

#[test]
fn disabled_aging_prevents_a_write_without_discarding_frequency_learning() {
    let (c, now) = learned();
    let config = profile();
    assert_eq!(c.aging_target_with_config(now, 5, config), Some(6));
    let disabled = Config {
        enabled: false,
        ..config
    };
    assert_eq!(c.aging_target_with_config(now, 5, disabled), None);
    assert_eq!(
        c.calibration_status(now, disabled, false, false),
        "Disabled"
    );
    assert!(c.rtc_qualified(now) && c.rtc_frequency.valid);
    assert_eq!(c.aging_target_with_config(now, 5, config), Some(6));
}

#[test]
fn configured_gain_polarity_step_and_register_clamps_match_c() {
    let (c, now) = learned();
    for invert in [false, true] {
        for gain in [0.0001, 0.01, 0.1, 0.25, 1.] {
            for max_step in [0, 1, 4, 255] {
                for current in [i8::MIN, -8, 0, 5, i8::MAX] {
                    let config = Config {
                        invert,
                        ppm_per_lsb: gain,
                        max_step,
                        ..profile()
                    };
                    let fast = c.rtc_frequency.frequency_error_ppm * if invert { -1. } else { 1. };
                    let delta = unsafe { rtc_aging_delta(fast, gain, max_step, current as i32) };
                    let expected = (delta != 0).then_some((current as i32 + delta) as i8);
                    assert_eq!(c.aging_target_with_config(now, current, config), expected);
                }
            }
        }
    }
}

#[test]
fn custom_learning_and_trim_interval_guards_remain_independent() {
    let (mut c, now) = learned();
    let config = profile();
    let longer = Config {
        window_seconds: 2000,
        ..config
    };
    assert_eq!(c.aging_target_with_config(now, 5, longer), None);
    assert_eq!(c.calibration_status(now, longer, false, false), "Learning");
    let many = Config {
        min_samples: c.rtc_frequency.count + 1,
        ..config
    };
    assert_eq!(c.aging_target_with_config(now, 5, many), None);
    let exact = Config {
        min_samples: c.rtc_frequency.count,
        ..config
    };
    assert_eq!(c.aging_target_with_config(now, 5, exact), Some(6));
    c.last_aging_adjust_ns = now - 100 * NS as u64;
    assert_eq!(c.aging_target_with_config(now, 5, config), None);
    assert_eq!(
        c.calibration_status(now, config, false, false),
        "Waiting / trim interval"
    );
    c.last_aging_adjust_ns = now + 1;
    assert_eq!(
        c.aging_target_with_config(
            now,
            5,
            Config {
                window_seconds: 0,
                ..config
            }
        ),
        None
    );
}

#[test]
fn invalid_config_reference_and_uncertainty_cannot_qualify_a_trim() {
    let (c, now) = learned();
    for config in [
        Config {
            ppm_per_lsb: 0.,
            ..profile()
        },
        Config {
            ppm_per_lsb: f64::NAN,
            ..profile()
        },
        Config {
            max_uncertainty_ppm: -1.,
            ..profile()
        },
        Config {
            max_step: 256,
            ..profile()
        },
    ] {
        assert_eq!(c.aging_target_with_config(now, 5, config), None);
        assert_eq!(
            c.calibration_status(now, config, false, false),
            "Invalid configuration"
        );
    }
    assert_eq!(
        c.aging_target_with_config(now + 3_000_000_000, 5, profile()),
        None
    );
    assert_eq!(
        c.calibration_status(now, profile(), true, false),
        "Applying trim"
    );
    assert_eq!(
        c.calibration_status(now, profile(), false, true),
        "Paused / conversion fault"
    );
    for value in [f64::NAN, f64::INFINITY, -1., 0.2] {
        let mut bad = c;
        bad.rtc_frequency.uncertainty_ppm = value;
        assert_eq!(bad.aging_target_with_config(now, 5, profile()), None);
        assert_eq!(
            bad.calibration_status(now, profile(), false, false),
            "Learning / uncertainty"
        );
    }
}
