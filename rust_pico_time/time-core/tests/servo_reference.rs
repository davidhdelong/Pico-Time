use pico_time_core::servo::Servo;
#[repr(C)]
#[derive(Default)]
struct Reference {
    period: u64,
    rate: i64,
    innovation: i64,
    median: u64,
    mad: u64,
    threshold: u64,
    rejected: u32,
    valid: bool,
}
extern "C" {
    fn servo_reference_reset(valid: bool, period: u64, rate: i64);
    fn servo_reference_update(measured: u64, out: *mut Reference) -> bool;
}

#[test]
fn actual_c_servo_matches_drift_noise_outliers_wrap_and_rate_rails() {
    // The oracle has C globals, so all differential sequences run in one test.
    let mut seed = 12345u64;
    for (valid, initial, rate) in [
        (false, 1_000_000_000, 0),
        (true, 995_000_000, -200_000),
        (true, 1_005_000_000, 200_000),
    ] {
        let mut rust = Servo::new();
        rust.valid = valid;
        rust.period_ns = initial;
        rust.rate_ns_per_sec = rate;
        unsafe {
            servo_reference_reset(valid, initial, rate);
        }
        for i in 0..20_000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let noise = (seed >> 32) as i64 % 1001 - 500;
            let ramp = (i % 3000) as i64 * 3 - 4500;
            let spike = if i % 197 == 0 {
                700_000
            } else if i % 199 == 0 {
                -900_000
            } else {
                0
            };
            let measured = (1_000_025_000i64 + ramp + noise + spike) as u64;
            let mut c = Reference::default();
            let accepted = unsafe { servo_reference_update(measured, &mut c) };
            assert_eq!(rust.update(measured), accepted, "sample {i}");
            assert_eq!(
                (rust.period_ns, rust.rate_ns_per_sec, rust.innovation_ns),
                (c.period, c.rate, c.innovation)
            );
            assert_eq!(
                (rust.median_ns(), rust.mad_ns(), rust.threshold_ns()),
                (c.median, c.mad, c.threshold)
            );
            assert_eq!((rust.rejected, rust.valid), (c.rejected, c.valid));
        }
        let saved = (rust.valid, rust.period_ns, rust.rate_ns_per_sec);
        rust.recover();
        assert_eq!((rust.valid, rust.period_ns, rust.rate_ns_per_sec), saved);
        assert_eq!(
            (rust.jitter_count, rust.rejected, rust.median_ns()),
            (0, 0, 0)
        );
    }
}

#[test]
fn rejected_intervals_increase_error_budget_then_age_out() {
    let mut s = Servo::new();
    for _ in 0..60 {
        assert!(s.update(1_000_020_000));
    }
    assert_eq!(s.jitter_rms_ns(), 2582); // ceil(20000/sqrt(60))
    assert!(!s.update(1_001_020_000));
    assert_eq!(s.jitter_range_ns(), (0, 1_000_000));
    assert!(s.jitter_rms_ns() > 129_000);
    assert_eq!(s.period_ns, 1_000_020_000);
    for _ in 0..60 {
        assert!(s.update(1_000_020_000));
    }
    assert_eq!(s.jitter_rms_ns(), 0);
    assert_eq!(s.jitter_range_ns(), (0, 0));
    assert!(!s.update(5_000_000_000));
    assert_eq!(s.jitter_rms_ns(), 0);
}

#[test]
fn pulse_outliers_demote_quality_and_require_contiguous_recovery() {
    use pico_time_core::{clock::Clock, ntp};
    let mut c = Clock::new();
    for i in 1..=120 {
        let p = i * 1_000_020_000;
        c.pulse(p);
        assert!(c.fix(1_790_000_000 + i as i64, p + 20_000_000, p + 100_000_000));
    }
    assert_eq!(c.stratum(120 * 1_000_020_000 + 500_000_000), 1);
    let learned = c.pps_period_ns();
    for i in 121..=126 {
        let p = i * 1_000_020_000 + if i == 121 { 300_000 } else { 0 };
        c.pulse(p);
        assert!(c.fix(1_790_000_000 + i as i64, p + 20_000_000, p + 100_000_000));
        assert_eq!(c.pps_period_ns(), learned, "outlier never retunes rate");
        let mut request = [0; 48];
        request[0] = 0x23;
        let response = ntp::reply(&request, &c, p + 200_000_000, p + 210_000_000).unwrap();
        // C serves the last trusted pulse for its remaining 1.5 s freshness
        // window. A rejected new interval must not replace that reference.
        assert_eq!(
            response[1],
            if i == 121 || i == 126 { 1 } else { 16 },
            "sample {i}"
        );
        if i == 121 {
            assert_eq!(c.trusted_pps, 120 * 1_000_020_000);
            assert_eq!(
                u32::from_be_bytes(response[16..20].try_into().unwrap()),
                (1_790_000_120u64 + 2_208_988_800) as u32
            );
            assert_eq!(c.stratum(p + 600_000_000), 16);
        }
    }
    assert_eq!(c.servo.rejected, 2);
    assert!(c.servo.jitter_rms_ns() > 50_000);
    assert!(c.uncertainty_ns(126 * 1_000_020_000 + 300_000_000) > 300_000);
    c.capture_fault();
    assert_eq!(c.pps_period_ns(), learned);
    assert_eq!(c.servo.jitter_count, 0);
    assert!(!c.gps_locked(127 * 1_000_020_000));
}
