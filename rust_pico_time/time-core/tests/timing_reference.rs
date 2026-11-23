//! Run identical observations through native Rust and the original C library.
//! FFI is restricted to this host test; it is never linked into ARM firmware.
use pico_time_core::timing::*;

unsafe extern "C" {
    fn rtc_phase_observe(f: *mut PhaseFilter, phase: i64) -> bool;
    fn rtc_frequency_observe(f: *mut FrequencyFilter, now: u64, phase: i64) -> bool;
    fn rtc_aging_delta(fast: f64, sensitivity: f64, max_step: u32, current: i32) -> i32;
    fn rtc_holdover_error_ns(h: *const Holdover, now: u64) -> u64;
    fn rtc_holdover_within_policy(h: *const Holdover, now: u64) -> bool;
    fn rtc_32k_frequency(elapsed: u64, cycles: u32, pps: u32, out: *mut f64) -> bool;
    fn gnss_recovery_observe(g: *mut Recovery, edge: u64, accepted: bool) -> bool;
    fn utc_continuity_update(c: *mut Continuity, counter: u64, target: i64) -> i64;
    fn rtc_status_output_bits(status: u8, enable: bool) -> u8;
    fn timing_select(o: *const Observation, h: *mut Holdover, c: *mut Continuity) -> SelectedTime;
}
fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-8, "{a} != {b}");
}
fn rand(state: &mut u64) -> u64 {
    *state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
    *state
}

#[test]
fn c_phase_filter_matches_rust_with_jitter_outliers_and_reacquisition() {
    for base in [-440_000_000, -18_000_000, 0, 18_000_000, 440_000_000] {
        let (mut r, mut c) = (PhaseFilter::default(), PhaseFilter::default());
        let mut seed = 17;
        for i in 0..1200 {
            if i == 600 {
                r = PhaseFilter::default();
                c = PhaseFilter::default();
            }
            let noise = match i % 53 {
                0 => 500_000_000,
                1 => 100_000_000,
                _ => (rand(&mut seed) % 20001) as i64 - 10000,
            };
            let phase = base + noise;
            let expected = unsafe { rtc_phase_observe(&mut c, phase) };
            assert_eq!(r.observe(phase), expected);
            assert_eq!(
                (
                    r.count,
                    r.index,
                    r.sample_count,
                    r.reject_count,
                    r.qualifying_samples,
                    r.offset_ns,
                    r.jitter_ns,
                    r.qualified
                ),
                (
                    c.count,
                    c.index,
                    c.sample_count,
                    c.reject_count,
                    c.qualifying_samples,
                    c.offset_ns,
                    c.jitter_ns,
                    c.qualified
                )
            );
        }
    }
}

#[test]
fn c_frequency_filter_matches_rust_across_ring_wrap_and_noisy_slopes() {
    for drift in [-20_000, -12000, 0, 12000, 20000] {
        let (mut r, mut c) = (FrequencyFilter::default(), FrequencyFilter::default());
        let mut seed = 41;
        for i in 0..450u64 {
            let now = 1_000_000_000 + i * SLOPE_INTERVAL_NS;
            let phase = 18_000_000 + i as i64 * drift + (rand(&mut seed) % 1001) as i64 - 500;
            let expected = unsafe { rtc_frequency_observe(&mut c, now, phase) };
            assert_eq!(r.observe(now, phase), expected);
            assert_eq!(
                (r.count, r.index, r.duration_ns, r.valid),
                (c.count, c.index, c.duration_ns, c.valid)
            );
            close(r.frequency_error_ppm, c.frequency_error_ppm);
            close(r.uncertainty_ppm, c.uncertainty_ppm);
            assert_eq!(r.observe(now + 1_000_000_000, phase), unsafe {
                rtc_frequency_observe(&mut c, now + 1_000_000_000, phase)
            });
        }
    }
}

#[test]
fn c_trim_bounds_status_flags_and_holdover_policy_match() {
    for current in i8::MIN..=i8::MAX {
        for fast in [
            -100.,
            -4.,
            -0.15,
            -0.1,
            -0.01,
            0.,
            0.01,
            0.1,
            0.15,
            4.,
            100.,
            f64::NAN,
        ] {
            assert_eq!(aging_delta(fast, 0.1, 4, current), unsafe {
                rtc_aging_delta(fast, 0.1, 4, current as i32)
            });
        }
        let status = current as u8;
        for enabled in [false, true] {
            assert_eq!(status_output_bits(status, enabled), unsafe {
                rtc_status_output_bits(status, enabled)
            });
        }
    }
    for ppm in [0., 0.01, 0.1, 5., 100., f64::INFINITY, -1., f64::NAN] {
        let h = Holdover {
            active: true,
            start_ns: 1_000_000_000,
            initial_error_ns: 100000,
            frequency_uncertainty_ppm: ppm,
        };
        for age in [0, 1, 60, 3600, 20000, 86400, 86401] {
            let now = h.start_ns + age * 1_000_000_000;
            assert_eq!(h.error_ns(now), unsafe { rtc_holdover_error_ns(&h, now) });
            assert_eq!(h.within_policy(now), unsafe {
                rtc_holdover_within_policy(&h, now)
            });
        }
    }
}

#[test]
fn c_32k_scale_and_gnss_recovery_match() {
    for elapsed in [
        0,
        500_000_000,
        64_000_000_000,
        64_000_640_000,
        64_000_006_400,
    ] {
        for period in [0, 999_990_000, 1_000_000_000, 1_000_010_000] {
            let mut ppm = 0.;
            let accepted = unsafe { rtc_32k_frequency(elapsed, 64 * 32768, period, &mut ppm) };
            assert_eq!(
                frequency_32k(elapsed, 64 * 32768, period).is_some(),
                accepted
            );
            if accepted {
                close(frequency_32k(elapsed, 64 * 32768, period).unwrap(), ppm);
            }
        }
    }
    let (mut r, mut c) = (Recovery::default(), Recovery::default());
    let mut edge = 0;
    for i in 0..300 {
        edge += if i % 27 == 0 {
            2_000_000_000
        } else {
            1_000_000_000
        };
        let accepted = i % 33 != 0;
        assert_eq!(r.observe(edge, accepted), unsafe {
            gnss_recovery_observe(&mut c, edge, accepted)
        });
        assert_eq!((r.good_pulses, r.locked), (c.good_pulses, c.locked));
    }
}

#[test]
fn c_continuity_matches_rust_forward_and_historical_during_both_slew_signs() {
    for sign in [-1, 1] {
        let (mut r, mut c) = (Continuity::default(), Continuity::default());
        let epoch = 1_788_820_000i64 * 1_000_000_000;
        for n in 1..=4000u64 {
            let counter = n * 1_000_000_000;
            let target = epoch + counter as i64 + if n < 3600 { sign * n as i64 * 5000 } else { 0 };
            assert_eq!(r.update(counter, target), unsafe {
                utc_continuity_update(&mut c, counter, target)
            });
            let saved = r;
            assert_eq!(r.update(counter - 10_000_000, 0), unsafe {
                utc_continuity_update(&mut c, counter - 10_000_000, 0)
            });
            assert_eq!(
                (r.counter_ns, r.utc_ns, r.residual_ns),
                (saved.counter_ns, saved.utc_ns, saved.residual_ns)
            );
            close(r.rate, c.rate);
        }
    }
}

#[test]
fn c_source_selection_matches_rust_through_loss_recovery_and_expiration() {
    for sign in [-1, 1] {
        let (mut rh, mut ch) = (Holdover::default(), Holdover::default());
        let (mut rc, mut cc) = (Continuity::default(), Continuity::default());
        let mut o = Observation {
            now_ns: 10_000_000_000,
            pps_ns: 10_000_000_000,
            pps_epoch_s: 1_788_800_000,
            pps_period_ns: 1_000_000_000,
            pps_timeout_ns: 1_500_000_000,
            rtc_valid: true,
            rtc_edge_ns: 10_018_000_000,
            rtc_qualified_ns: 10_000_000_000,
            rtc_epoch_s: 1_788_800_000,
            rtc_phase_ns: 18_000_000,
            rtc_period_ns: 1_000_000_000,
            rtc_timeout_ns: 2_500_000_000,
            rtc_uncertainty_ppm: 5.,
            coarse_valid: true,
            coarse_rtc: true,
            coarse_epoch_s: 1_788_800_000,
            ..Default::default()
        };
        for sec in 0..1200u64 {
            o.now_ns = (10 + sec) * 1_000_000_000 + 100_000_000;
            if sec >= 2 {
                o.rtc_edge_ns = (((10 + sec) * 1_000_000_000) as i64
                    + 18_000_000
                    + sign * sec as i64 * 5000) as u64;
                o.rtc_epoch_s = 1_788_800_000 + sec as i64;
                o.coarse_epoch_s = o.rtc_epoch_s;
            }
            if (1004..1060).contains(&sec) {
                o.pps_ns = (10 + sec) * 1_000_000_000;
                o.pps_epoch_s = 1_788_800_000 + sec as i64;
            }
            if sec == 1100 {
                o.now_ns += 86400 * 1_000_000_000;
                o.rtc_edge_ns = o.now_ns - 100_000_000;
                o.rtc_epoch_s += 86400;
            }
            let r = select(&o, &mut rh, &mut rc);
            let c = unsafe { timing_select(&o, &mut ch, &mut cc) };
            assert_eq!(
                (r.valid, r.quality, r.unix_sec, r.fraction),
                (c.valid, c.quality, c.unix_sec, c.fraction),
                "second {sec}"
            );
            assert_eq!(
                (rh.active, rh.start_ns, rh.initial_error_ns),
                (ch.active, ch.start_ns, ch.initial_error_ns)
            );
        }
        o.pps_ns = 0;
        o.rtc_valid = false;
        for (valid, rtc) in [(true, true), (true, false), (false, false)] {
            o.coarse_valid = valid;
            o.coarse_rtc = rtc;
            let r = select(&o, &mut rh, &mut rc);
            let c = unsafe { timing_select(&o, &mut ch, &mut cc) };
            assert_eq!(
                (r.valid, r.quality, r.unix_sec, r.fraction),
                (c.valid, c.quality, c.unix_sec, c.fraction)
            );
        }
    }
}
