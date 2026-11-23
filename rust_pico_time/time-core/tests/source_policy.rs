use pico_time_core::{
    clock::Clock,
    epoch,
    indicators::{Indicators, Mode},
    ntp,
    timing::Quality,
    NS,
};
fn acquired(n: u64) -> Clock {
    let mut c = Clock::new();
    for i in 1..=n {
        let p = i * NS as u64;
        c.pulse(p);
        assert!(c.fix(1_790_000_000 + i as i64, p + 20_000_000, p + 100_000_000));
        c.rtc_edge(p + 300_000_000);
    }
    c
}

#[test]
fn calendar_only_boot_is_available_but_never_ntp_synchronized() {
    let mut c = Clock::new();
    let t = epoch(2000, 1, 1, 0, 0, 0).unwrap();
    c.rtc_calendar_sample(Some(t), 1_000_000_000);
    assert_eq!(c.source_quality(1_500_000_000), Quality::CoarseRtc);
    assert_eq!(c.stratum(1_500_000_000), 16);
    assert_eq!(c.utc_ns(1_500_000_000), Some(t * NS));
    let i = Indicators::snapshot(&c, 1_500_000_000);
    assert_eq!(i.mode, Mode::Rtc);
    assert!(i.on && i.colon_on);
    let mut req = [0; 48];
    req[0] = 0x23;
    let p = ntp::reply(&req, &c, 1_500_000_000, 1_510_000_000).unwrap();
    assert_eq!(p[0], 0xe4);
    assert_eq!(p[1], 16);
    assert_eq!(&p[12..16], b"LOCL");
    assert!(p[32..].iter().any(|&b| b != 0));
    c.rtc_calendar_sample(None, 2_000_000_000);
    assert_eq!(c.source_quality(2_000_000_000), Quality::None);
    assert!(!Indicators::snapshot(&c, 2_000_000_000).on);
}

#[test]
fn gnss_without_pps_supplies_only_coarse_utc() {
    let mut c = Clock::new();
    assert!(!c.fix(1_790_000_001, 1_000_000_000, 1_100_000_000));
    assert_eq!(c.source_quality(1_200_000_000), Quality::CoarseGps);
    assert_eq!(c.stratum(1_200_000_000), 16);
    let i = Indicators::snapshot(&c, 1_200_000_000);
    assert_eq!(i.mode, Mode::Off);
    assert!(i.utc_seconds.is_some());
    assert!(!i.colon_on);
}

#[test]
fn physical_placement_is_required_before_precision_can_be_advertised() {
    let mut c = acquired(120);
    c.physical_bounds_required = true;
    assert_eq!(c.stratum(120_500_000_000), 16);
    assert_eq!(c.uncertainty_ns(120_500_000_000), u64::MAX);
    c.pps_bracket(119_999_990_000, 120_000_010_000);
    assert_eq!(c.stratum(120_500_000_000), 1);
    assert!(c.uncertainty_detail(120_500_000_000).placement_valid);
    assert!(c.uncertainty_ns(120_500_000_000) < 200_000);
    c.pulse(121_000_000_000);
    assert_eq!(c.stratum(121_100_000_000), 1); // retain the previous bounded reference
    assert_eq!(c.trusted_pps, 120_000_000_000);
    c.pps_bracket(120_999_990_000, 121_000_010_000);
    assert_eq!(c.stratum(121_100_000_000), 1);
}

#[test]
fn first_missing_pps_never_repeats_the_rtc_second() {
    let mut c = acquired(120);
    let before = c.utc_ns(120_500_000_000).unwrap();
    // At 121.3 s the old PPS is still within its 1.5 s grace. Reusing its
    // label for another SQW would lose one UTC second and destroy holdover.
    for n in 121..=130 {
        c.rtc_edge(n * NS as u64 + 300_000_000);
    }
    assert_eq!(c.source_quality(130_500_000_000), Quality::RtcSqw);
    assert_eq!(c.utc_ns(130_500_000_000), Some(before + 10 * NS));
}

#[test]
fn sqw_discovery_selects_one_polarity_and_ignores_the_other_half_cycle() {
    let mut c = Clock::new();
    for n in 1..=140 {
        let p = n * NS as u64;
        c.pulse(p);
        assert!(c.fix(1_790_000_000 + n as i64, p + 20_000_000, p + 100_000_000));
        c.rtc_edge_level(p + 490_000_000, true); // outside +/-450 ms discovery
        c.rtc_edge_level(p + 990_000_000, false); // -10 ms: accepted falling edge
    }
    assert!(c.rtc_qualified(140_995_000_000));
    assert!((c.rtc_phase.offset_ns + 10_000_000).abs() < 1000);
    let count = c.rtc_phase.sample_count;
    c.rtc_edge_level(141_490_000_000, true);
    assert_eq!(c.rtc_phase.sample_count, count);
}

#[test]
fn six_hour_aging_guard_retains_trim_until_qualified_and_resets_after_apply() {
    let mut c = Clock::new();
    for n in 1..=21800u64 {
        let p = n * NS as u64;
        c.pulse(p);
        assert!(c.fix(1_790_000_000 + n as i64, p + 20_000_000, p + 100_000_000));
        let edge = p + 180_000_000 - n * 100; // RTC +0.1 ppm fast
        c.rtc_edge(edge);
        if n < 21660 {
            assert_eq!(c.aging_target(edge, 5), None);
        }
    }
    // A fast RTC reaches its nominal 120th edge slightly before 120 counter
    // seconds, so the C estimator may sample every 121 edges. Wait for its
    // actual measured window, not merely six hours of loop iterations.
    let now = 21800 * NS as u64 + 180_000_000 - 21800 * 100;
    assert!(c.rtc_frequency.valid);
    assert_eq!(c.aging_target(now, 5), Some(6));
    assert_eq!(c.aging_target(now, 127), None);
    assert_eq!(c.aging_target(now + 3_000_000_000, 5), None);
    let mut corrupt = c;
    corrupt.rtc_frequency.uncertainty_ppm = f64::NAN;
    assert_eq!(corrupt.aging_target(now, 5), None);
    c.aging_applied(now);
    assert!(!c.rtc_phase.qualified && !c.rtc_frequency.valid);
    assert_eq!(c.aging_target(now, 6), None);
}

#[test]
fn expiration_demotes_precision_but_preserves_calendar_and_monotonic_time() {
    let mut c = acquired(120);
    let mut last = c.utc_ns(120_500_000_000).unwrap();
    for n in 121..=86530u64 {
        let edge = n * NS as u64 + 300_000_000;
        c.rtc_calendar_sample(Some(1_790_000_000 + n as i64), edge);
        c.rtc_edge(edge);
        let now = n * NS as u64 + 500_000_000;
        let utc = c.utc_ns(now).unwrap();
        assert!(utc > last);
        last = utc;
    }
    assert_eq!(c.source_quality(86_530_500_000_000), Quality::CoarseRtc);
    assert_eq!(c.stratum(86_530_500_000_000), 16);
    let i = Indicators::snapshot(&c, 86_530_500_000_000);
    assert_eq!(i.mode, Mode::Rtc);
    assert!(i.on && i.colon_on);
}
