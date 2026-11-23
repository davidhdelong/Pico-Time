use pico_time_core::{
    clock::Clock,
    ntp,
    timing::{Holdover, Quality},
};

fn locked() -> Clock {
    let mut c = Clock::new();
    for i in 1..=120 {
        let p = i * 1_000_000_000;
        c.pulse(p);
        assert!(c.fix(1_790_000_000 + i as i64, p + 20_000_000, p + 100_000_000));
        c.rtc_edge(p + 300_000_000);
    }
    c
}
fn reference(c: &Clock, t: u64) -> ([u8; 8], u8) {
    let mut req = [0; 48];
    req[0] = 0x23;
    let reply = ntp::reply(&req, c, t, t + 1_000_000).unwrap();
    (reply[16..24].try_into().unwrap(), reply[1])
}

#[test]
fn references_use_integer_source_labels_and_last_qualified_rtc_epoch() {
    let mut c = locked();
    let stamp = |epoch: i64| {
        let mut s = [0; 8];
        s[..4].copy_from_slice(&((epoch + 2_208_988_800) as u32).to_be_bytes());
        s
    };
    // New PPS is already labelled even before its following UART message.
    c.pulse(121_000_000_000);
    assert_eq!(reference(&c, 121_010_000_000), (stamp(1_790_000_121), 1));
    assert!(c.fix(1_790_000_121, 121_020_000_000, 121_100_000_000));
    c.rtc_edge(121_300_000_000);
    c.rtc_edge(122_300_000_000);
    c.rtc_edge(123_300_000_000);
    assert_eq!(c.source_quality(123_500_000_000), Quality::RtcSqw);
    // Holdover advances served UTC but never invents a later GNSS reference.
    assert_eq!(reference(&c, 123_500_000_000), (stamp(1_790_000_121), 2));
    let before = c.continuity.counter_ns;
    let _ = reference(&c, 123_500_000_000);
    assert_eq!(c.continuity.counter_ns, before);
}

#[test]
fn historical_readback_includes_both_possible_slew_directions() {
    let mut c = locked();
    let t = 120_500_000_000;
    c.tick(t);
    let baseline = c.uncertainty_detail(t);
    c.continuity.counter_ns = t + 12_345_678;
    let observed = c.uncertainty_detail(t);
    assert_eq!(observed.total_ns, baseline.total_ns + 12_346);
    assert_eq!(observed.slew_ns, baseline.slew_ns + 12_346);
    assert_eq!(c.continuity.counter_ns, t + 12_345_678);
}

#[test]
fn fresh_calendar_does_not_hide_expired_holdover_error() {
    let mut c = Clock::new();
    let t = 4_100_000_000_000;
    c.rtc_calendar_sample(Some(1_790_004_100), t);
    c.holdover = Holdover {
        active: true,
        start_ns: 1_000_000_000,
        initial_error_ns: 100_000_000,
        frequency_uncertainty_ppm: 1000.,
    };
    let u = c.uncertainty_detail(t + 100_000_000);
    assert_eq!(c.stratum(t + 100_000_000), 16);
    assert_eq!(u.total_ns, c.holdover.error_ns(t + 100_000_000));
    assert!(u.total_ns > 4_000_000_000);
    assert_eq!(reference(&c, t + 100_000_000), ([0; 8], 16));
}
