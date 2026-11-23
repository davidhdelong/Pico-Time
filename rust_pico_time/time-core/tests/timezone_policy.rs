use pico_time_core::{
    clock::Clock,
    indicators::Indicators,
    ntp, timezone,
    timezone_policy::{Config, Mode, Policy, Position},
};

fn position(lat: f64, lon: f64, received_ns: u64) -> Position {
    Position {
        latitude_e7: (lat * 1e7).round() as i32,
        longitude_e7: (lon * 1e7).round() as i32,
        received_ns,
    }
}
fn update(p: &mut Policy, lat: f64, lon: f64, n: u64) -> pico_time_core::timezone_policy::View {
    let t = n * 1_000_000_000;
    p.update(
        Some(position(lat, lon, t)),
        t + 1000,
        Some(1_790_000_000 + n as i64),
    )
}
#[test]
fn manual_and_utc_do_not_require_or_follow_gps() {
    for (mode, expected) in [
        (Mode::Utc, "UTC"),
        (
            Mode::Manual(timezone::id_from_name("Asia/Kathmandu").unwrap()),
            "Asia/Kathmandu",
        ),
    ] {
        let mut p = Policy::new(Config {
            mode,
            ..Config::DEFAULT
        });
        let v = p.update(None, 0, None);
        assert!(v.valid);
        assert!(!v.source_gps);
        assert_eq!(timezone::name(v.zone), expected);
        assert_eq!(
            timezone::name(update(&mut p, 40.7128, -74.0060, 1).zone),
            expected
        );
    }
    assert_eq!(timezone::id_from_name("UTC"), Some(0));
    assert_eq!(timezone::id_from_name("Not/AZone"), None);
}

#[test]
fn auto_acquires_from_position_without_utc_and_retains_zone_on_loss() {
    let mut p = Policy::new(Config::DEFAULT);
    assert!(!p.view().valid);
    let v = p.update(
        Some(position(30.0927, -93.7199, 1_000_000_000)),
        1_000_001_000,
        None,
    );
    assert_eq!(timezone::name(v.zone), "America/Chicago");
    assert!(v.valid && v.source_gps);
    assert_eq!(v.last_lookup_utc, None);
    assert_eq!(p.update(None, 100_000_000_000, None).zone, v.zone);
}

#[test]
fn moving_then_stopping_across_a_boundary_accepts_three_fresh_confirmations() {
    let mut p = Policy::new(Config::DEFAULT);
    assert_eq!(
        timezone::name(update(&mut p, 30.4435, -85.0452, 1).zone),
        "America/Chicago"
    );
    let v = update(&mut p, 30.4325, -84.8, 2);
    assert_eq!(timezone::name(v.candidate), "America/New_York");
    assert_eq!(v.candidate_count, 1);
    assert_eq!(timezone::name(v.zone), "America/Chicago");
    // One retained message cannot supply extra confirmations.
    let retained = position(30.4325, -84.8, 2_000_000_000);
    for n in 1..10 {
        assert_eq!(
            p.update(Some(retained), 2_000_000_000 + n * 1000, None)
                .candidate_count,
            1
        );
    }
    assert_eq!(update(&mut p, 30.4325, -84.8, 3).candidate_count, 2);
    let v = update(&mut p, 30.4325, -84.8, 4);
    assert_eq!(timezone::name(v.zone), "America/New_York");
    assert_eq!(v.candidate_count, 0);
}

#[test]
fn returning_across_the_border_cancels_a_candidate() {
    let mut p = Policy::new(Config::DEFAULT);
    update(&mut p, 30.4435, -85.0452, 1);
    assert_eq!(update(&mut p, 30.4325, -84.8, 2).candidate_count, 1);
    assert_eq!(update(&mut p, 30.4435, -85.0452, 3).candidate_count, 0);
    assert_eq!(update(&mut p, 30.4325, -84.8, 4).candidate_count, 1);
}

#[test]
fn distance_gate_uses_kilometers_and_accumulates_small_steps() {
    let mut p = Policy::new(Config::DEFAULT);
    let first = update(&mut p, 30.0927, -93.7199, 1);
    // 0.02 degrees ~2.2 km: below the configured 15 km threshold.
    assert_eq!(
        update(&mut p, 30.1127, -93.7199, 2).last_lookup_utc,
        first.last_lookup_utc
    );
    // Individual small movements accumulate from the last actual lookup.
    for n in 3..=7 {
        assert_eq!(
            update(&mut p, 30.0927 + (n - 1) as f64 * 0.02, -93.7199, n).last_lookup_utc,
            first.last_lookup_utc
        );
    }
    assert_ne!(
        update(&mut p, 30.2327, -93.7199, 8).last_lookup_utc,
        first.last_lookup_utc
    );
}

#[test]
fn date_line_wrap_and_extreme_coordinates_do_not_overflow() {
    let mut p = Policy::new(Config::DEFAULT);
    let first = update(&mut p, 0., 179.99, 1);
    let v = update(&mut p, 0., -179.99, 2);
    assert_eq!(v.last_lookup_utc, first.last_lookup_utc);
    update(&mut p, 90., 0., 3);
    update(&mut p, -90., 180., 4);
    let mut extreme = Policy::new(Config {
        movement_km: u16::MAX,
        ..Config::DEFAULT
    });
    update(&mut extreme, 90., 0., 1);
    update(&mut extreme, -90., 180., 2);
}

#[test]
fn invalid_stale_future_and_reordered_positions_do_not_count() {
    let mut p = Policy::new(Config::DEFAULT);
    let bad = Position {
        latitude_e7: 900_000_001,
        longitude_e7: 0,
        received_ns: 1,
    };
    assert!(!p.update(Some(bad), 2, None).valid);
    let v = position(30.0927, -93.7199, 1_000_000_000);
    assert!(!p.update(Some(v), 999_999_999, None).valid);
    assert!(!p.update(Some(v), 4_000_000_001, None).valid);
    assert!(p.update(Some(v), 4_000_000_000, None).valid);
    let v = update(&mut p, 40.7128, -74.0060, 3);
    assert_eq!(v.candidate_count, 1);
    let old = position(40.7128, -74.0060, 2_000_000_000);
    assert_eq!(p.update(Some(old), 3_000_000_001, None).candidate_count, 1);
}

#[test]
fn dst_and_rule_range_still_update_without_navigation() {
    let ny = timezone::id_from_name("America/New_York").unwrap();
    let mut p = Policy::new(Config {
        mode: Mode::Manual(ny),
        ..Config::DEFAULT
    });
    for (utc, expected) in [
        (1_772_953_199, Some((-18000, false))),
        (1_772_953_200, Some((-14400, true))),
        (2_556_144_000, None),
    ] {
        let view = p.update(None, 0, Some(utc));
        assert_eq!(timezone::offset(view.zone, utc), expected);
    }
}

#[test]
fn presentation_changes_cannot_change_ntp_utc_or_hardware_phase() {
    let mut c = Clock::new();
    for n in 1..=120 {
        let edge = n * 1_000_000_000;
        c.pulse(edge);
        assert!(c.fix(
            1_790_000_001 + n as i64,
            edge + 20_000_000,
            edge + 100_000_000
        ));
    }
    let now = 120_500_000_000;
    let mut request = [0; 48];
    request[0] = 0x23;
    let expected = ntp::reply(&request, &c, now, now + 1000).unwrap();
    let indicator = Indicators::snapshot(&c, now);
    for mode in [
        Mode::Auto,
        Mode::Utc,
        Mode::Manual(timezone::id_from_name("Asia/Kathmandu").unwrap()),
    ] {
        let mut policy = Policy::new(Config {
            mode,
            movement_km: 0,
            confirmations: 1,
        });
        let view = policy.update(
            Some(position(40.7128, -74.0060, now)),
            now,
            c.utc_ns(now).map(|t| t / 1_000_000_000),
        );
        let off = timezone::offset(view.zone, indicator.utc_seconds.unwrap())
            .unwrap()
            .0;
        assert_eq!(
            indicator.digits(off)[1] & 0x80,
            indicator.digits(0)[1] & 0x80
        );
        assert_eq!(ntp::reply(&request, &c, now, now + 1000).unwrap(), expected);
        assert_eq!(Indicators::snapshot(&c, now), indicator);
    }
}
