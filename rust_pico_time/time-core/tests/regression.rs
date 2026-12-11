use pico_time_core::{
    civil,
    clock::{pio_elapsed, pio_first, Clock},
    epoch,
    gnss::{self, Ubx},
    ntp, rtc, timezone, NS,
};

fn line(body: &str) -> String {
    let sum = body.bytes().fold(0, |a, b| a ^ b);
    format!("${body}*{sum:02X}")
}
fn locked(seconds: u64) -> Clock {
    let mut c = Clock::new();
    for s in 1..=seconds {
        let t = s * NS as u64;
        c.pulse(t);
        assert!(c.fix(1_790_000_000 + s as i64, t + 50_000_000, t + 150_000_000));
        c.rtc_edge(t + 300_000_000);
    }
    c
}

#[test]
fn calendar_roundtrip_and_invalid() {
    for y in 2020..=2050 {
        for m in 1..=12 {
            for d in 1..=31 {
                if let Some(t) = epoch(y, m, d, 23, 59, 59) {
                    assert_eq!(civil(t), (y, m, d, 23, 59, 59));
                    assert_eq!(
                        rtc::decode(&rtc::encode(t).unwrap()[1..].try_into().unwrap()),
                        Some(t)
                    );
                }
            }
        }
    }
    assert!(epoch(2025, 2, 29, 0, 0, 0).is_none());
    assert!(epoch(2024, 2, 29, 0, 0, 0).is_some());
    assert!(epoch(2026, 1, 1, 0, 0, 60).is_none());
}

#[test]
fn nmea_validation() {
    let good = line("GNRMC,123456.00,A,3005.562,N,09343.194,W,0,0,201126,,,A");
    let f = gnss::rmc(good.as_bytes()).unwrap();
    assert_eq!(f.epoch, epoch(2026, 11, 20, 12, 34, 56).unwrap());
    assert_eq!(f.lat_e7, 300_927_000);
    assert_eq!(f.lon_e7, -937_199_000);
    let void = line("GPRMC,123456,V,3005.562,N,09343.194,W,0,0,201126,,,A");
    assert!(matches!(gnss::rmc_status(void.as_bytes()), Some(gnss::Rmc::Void)));
    assert!(gnss::rmc(void.as_bytes()).is_none());
    let bad_date = line("GPRMC,123456,V,3005.562,N,09343.194,W,0,0,320126,,,A");
    assert!(gnss::rmc_status(bad_date.as_bytes()).is_none());
    for coord in ["NaN", "inf", "3005.5z", "9060.0", "-3005.0"] {
        let f = gnss::rmc(
            line(&format!(
                "GPRMC,123456,A,{coord},N,09343.194,W,0,0,201126,,,A"
            ))
            .as_bytes(),
        )
        .unwrap();
        assert!(!f.position_valid);
        assert_eq!(f.epoch, epoch(2026, 11, 20, 12, 34, 56).unwrap());
    }
    let mut corrupt = good.into_bytes();
    corrupt[10] ^= 1;
    assert!(gnss::rmc(&corrupt).is_none());
    assert!(gnss::rmc_status(&corrupt).is_none());
    assert!(
        gnss::rmc(line("GPRMC,123456.20,A,3005.562,N,09343.194,W,0,0,201126,,,A").as_bytes())
            .is_some()
    );
}

fn pvt() -> Vec<u8> {
    let mut p = vec![0u8; 92];
    p[4..6].copy_from_slice(&2026u16.to_le_bytes());
    p[6] = 11;
    p[7] = 20;
    p[11] = 7;
    p[20] = 3;
    p[21] = 1;
    p[23] = 12;
    p[24..28].copy_from_slice(&(-937199000i32).to_le_bytes());
    p[28..32].copy_from_slice(&300927000i32.to_le_bytes());
    let mut frame = vec![0xb5, 0x62, 1, 7, 92, 0];
    frame.extend(p);
    let (mut a, mut b) = (0u8, 0u8);
    for &c in &frame[2..] {
        a = a.wrapping_add(c);
        b = b.wrapping_add(a);
    }
    frame.extend([a, b]);
    frame
}
#[test]
fn ubx_streaming_checksum_overflow_recovery() {
    let mut parser = Ubx::new();
    for c in [0xb5, 0xb5, 0, 0xb5, 0x62, 0xff, 0xff, 0xff, 0xff] {
        assert!(parser.feed(c).is_none());
    }
    let frame = pvt();
    let mut fix = None;
    for &c in &frame {
        fix = parser.feed(c).or(fix);
    }
    assert_eq!(fix.unwrap().satellites, 12);
    for i in 2..frame.len() {
        let mut corrupt = frame.clone();
        corrupt[i] ^= 0x80;
        let mut parser = Ubx::new();
        assert!(corrupt.into_iter().all(|c| parser.feed(c).is_none()));
    }
    let mut p = frame[6..98].to_vec();
    p[11] = 3;
    assert!(gnss::nav_pvt(&p).is_none());
    p[11] = 7;
    p[21] = 0;
    assert!(gnss::nav_pvt(&p).is_none());
}

#[test]
fn cold_start_and_bad_pairing_fail_closed() {
    let mut c = Clock::new();
    assert_eq!(c.stratum(1), 16);
    assert!(c.utc_ns(1).is_none());
    c.pulse(1_000_000_000);
    assert!(!c.fix(1_790_000_001, 999_000_000, 1_100_000_000));
    assert!(!c.fix(1_790_000_001, 1_910_000_000, 1_920_000_000));
    assert!(!c.fix(1_790_000_001, 1_100_000_000, 1_700_000_000));
    assert!(c.fix(1_790_000_001, 1_050_000_000, 1_100_000_000));
    assert!(!c.fix(1_790_000_001, 1_050_000_000, 1_100_000_000));
    assert_eq!(c.stratum(1_100_000_000), 16);
}

#[test]
fn lock_loss_holdover_and_expiry() {
    let mut c = locked(120);
    assert_eq!(c.stratum(120_500_000_000), 1);
    assert!(c.rtc_samples >= 60);
    let at = c.utc_ns(120_500_000_000).unwrap();
    assert_eq!(at, 1_790_000_120 * NS + 500_000_000);
    for n in 121..=129 {
        c.rtc_edge(n * NS as u64 + 300_000_000);
    }
    assert_eq!(c.stratum(130_500_000_000), 2);
    assert_eq!(c.utc_ns(130_500_000_000), Some(at + 10 * NS));
    assert_eq!(c.stratum(133_000_000_000), 16); // missing SQW: C timeout is 2.5 s
    c.rtc_edge(3_800_300_000_000);
    assert_eq!(c.stratum(3_800_500_000_000), 16);
    c.capture_fault();
    assert_eq!(c.stratum(3_800_500_000_000), 16);
}

#[test]
fn servo_estimates_oscillator_drift_without_steps() {
    let mut c = Clock::new();
    let mut previous = None;
    for n in 1..=1000 {
        let p = n * 1_000_020_000u64;
        c.pulse(p);
        assert!(c.fix(1_790_000_000 + n as i64, p + 50_000_000, p + 100_000_000));
        if c.stratum(p + 100_000_000) == 1 {
            let t = c.utc_ns(p + 100_000_000).unwrap();
            if let Some(prev) = previous {
                assert!((999_900_000..=1_000_100_000).contains(&(t - prev)));
            }
            previous = Some(t);
        } else {
            previous = None; // Coarse startup is explicitly unsynchronized.
        }
    }
    assert!(c.phase_ns.abs() < 1000, "{}", c.phase_ns);
    assert!((c.frequency_ppb + 19999.6).abs() < 1.);
}

#[test]
fn changing_servo_rate_preserves_time_at_message_arrival() {
    let mut c = locked(120);
    let p = 121_000_010_000;
    c.pulse(p);
    let arrival = p + 400_000_000;
    let before = c.utc_ns(arrival).unwrap();
    assert!(c.fix(1_790_000_121, p + 50_000_000, arrival));
    assert_eq!(c.utc_ns(arrival), Some(before));
}

#[test]
fn ntp_versions_origin_unsync_and_fraction() {
    let mut req = [0; 48];
    req[0] = 0x23;
    req[2] = 6;
    req[40..].copy_from_slice(&1234567u64.to_be_bytes());
    let unsync = ntp::reply(&req, &Clock::new(), 1, 2).unwrap();
    assert_eq!(unsync[0], 0xe4);
    assert_eq!(unsync[1], 16);
    assert_eq!(&unsync[24..32], &req[40..48]);
    assert_eq!(&unsync[32..], &[0; 16]);
    let c = locked(120);
    let r = ntp::reply(&req, &c, 120_250_000_000, 120_500_000_000).unwrap();
    assert_eq!(r[0], 0x24);
    assert_eq!(r[1], 1);
    assert_eq!(&r[12..16], b"GPS ");
    assert_eq!(&r[44..48], &0x80000000u32.to_be_bytes());
    assert_eq!(&r[36..40], &0x40000000u32.to_be_bytes());
    req[0] = 0x1b;
    assert!(ntp::reply(&req, &c, 120_000_000_000, 120_000_000_000).is_some());
    req[0] = 0x24;
    assert!(ntp::reply(&req, &c, 0, 0).is_none());
    assert!(ntp::reply(&req[..47], &c, 0, 0).is_none());
}

#[test]
fn pio_wrap_and_long_run() {
    assert_eq!(pio_elapsed(100, 50), 1060);
    assert_eq!(pio_elapsed(0, u32::MAX), 90);
    assert_eq!(
        pio_first(u32::MAX - 49_999_999, 0, 1_000_001_000),
        Some((1_000_000_000, 0))
    );
    let mut total = 0u64;
    let mut x = u32::MAX;
    // Simulate 24 hours. Six overhead clocks per pulse, seven if X underflows.
    for _ in 0..86400 {
        let clocks = 100_000_000u64;
        let overhead = 6 + u64::from(x < 50_000_000);
        let decrements = (clocks - overhead) / 2;
        let next = x.wrapping_sub(decrements as u32);
        total += pio_elapsed(x, next);
        x = next;
    }
    // Odd underflow clock can land on either half of the 20 ns decrement grid.
    assert!(total.abs_diff(86400 * 1_000_000_000) < 20_000);
    assert!(pio_first(0, 10_000, 0).is_none());
}

#[test]
fn rtc_12hour_and_bad_bcd() {
    let mut p = [0, 0, 0x52, 1, 20, 0x11, 0x26];
    assert_eq!(civil(rtc::decode(&p).unwrap()).3, 0);
    p[2] = 0x72;
    assert_eq!(civil(rtc::decode(&p).unwrap()).3, 12);
    p[2] = 0x61;
    assert_eq!(civil(rtc::decode(&p).unwrap()).3, 13);
    p[1] = 0x6a;
    assert!(rtc::decode(&p).is_none());
}

#[test]
fn signal_32k_qualification_and_loss() {
    let mut s = rtc::Signal32k::new();
    for n in 0..=320 {
        s.report(n, n as u64 * NS as u64, true, 0.);
    }
    assert!(s.valid);
    assert!((s.frequency_hz - 32768.).abs() < 0.001);
    assert!(s.qualified(320_500_000_000));
    assert!(!s.present(323_000_000_000));
    assert!(!s.qualified(323_000_000_000));
    s.report(322, 322 * NS as u64, true, 0.);
    assert!(!s.valid);
    s.report(323, 323 * NS as u64, false, 0.);
    assert!(!s.valid);
    s.reset();
    assert!(s.enabled);
    assert_eq!(s.reports, 0);
    s.rate.enabled = false;
    s.reset();
    assert!(!s.enabled);
    assert!(!s.present(323_000_000_000));
}

#[test]
fn rtc_frequency_calibration_corrects_holdover_rate() {
    let mut c = Clock::new();
    // RTC is 10 ppm slow. Its edge falls 10 us later each UTC second.
    for n in 1..=1800u64 {
        let p = n * NS as u64;
        c.pulse(p);
        assert!(c.fix(1_790_000_000 + n as i64, p + 50_000_000, p + 100_000_000));
        c.rtc_edge(p + 300_000_000 + n * 10_000);
    }
    assert!(c.rtc_qualified(1_800_500_000_000));
    assert!(c.rtc_frequency.valid); // C's two-minute regression needs >=6 samples.
    assert!((c.rtc_frequency_ppb - 10_000.).abs() < 1.);
    for n in 1801..=1900u64 {
        c.rtc_edge(n * NS as u64 + 300_000_000 + n * 10_000);
    }
    let query = 1_900_600_000_000;
    assert_eq!(c.stratum(query), 2);
    // The C nine-sample median lags a drifting phase by up to the accepted
    // window's jitter. Its error budget must cover that deterministic lag.
    assert!(
        (c.utc_ns(query).unwrap() - (1_790_000_000 * NS + query as i64)).unsigned_abs()
            <= c.rtc_phase.jitter_ns + 1000
    );
    // Removing or delaying SQW invalidates holdover, even after qualification.
    c.rtc_edge(1_905_300_000_000);
    assert_eq!(c.stratum(1_905_500_000_000), 16);
}

#[test]
fn timezone_world_movement_dst_and_range() {
    let cases = [
        (30.0927, -93.7199, "America/Chicago"),
        (40.7128, -74.0060, "America/New_York"),
        (39.7392, -104.9903, "America/Denver"),
        (33.4484, -112.0740, "America/Phoenix"),
        (21.3069, -157.8583, "Pacific/Honolulu"),
        (61.2181, -149.9003, "America/Anchorage"),
        (51.5074, -0.1278, "Europe/London"),
        (48.8566, 2.3522, "Europe/Paris"),
        (35.6762, 139.6503, "Asia/Tokyo"),
        (28.6139, 77.2090, "Asia/Kolkata"),
        (27.7172, 85.3240, "Asia/Kathmandu"),
        (-33.8688, 151.2093, "Australia/Sydney"),
        (-34.9285, 138.6007, "Australia/Adelaide"),
        (-31.9505, 115.8605, "Australia/Perth"),
        (-41.2866, 174.7756, "Pacific/Auckland"),
        (47.5615, -52.7126, "America/St_Johns"),
        (-43.9509, -176.5617, "Pacific/Chatham"),
        (0., 0., "UTC"),
        (30.4435, -85.0452, "America/Chicago"),
        (30.4325, -84.9771, "America/New_York"),
        (30.4435, -85.0452, "America/Chicago"),
    ];
    for (lat, lon, expected) in cases {
        assert_eq!(
            timezone::name(timezone::from_coordinates(
                (lat * 1e7) as i32,
                (lon * 1e7) as i32
            )),
            expected
        );
    }
    let ny = timezone::ZONES
        .iter()
        .find(|z| z.3 == "America/New_York")
        .unwrap()
        .0;
    assert_eq!(timezone::offset(ny, 1772953199), Some((-18000, false)));
    assert_eq!(timezone::offset(ny, 1772953200), Some((-14400, true)));
    assert_eq!(timezone::offset(ny, 1762063200), Some((-18000, false)));
    let k = timezone::ZONES
        .iter()
        .find(|z| z.3 == "Asia/Kathmandu")
        .unwrap()
        .0;
    assert_eq!(timezone::offset(k, 1772953200), Some((20700, false)));
    assert!(timezone::offset(k, 1577836800).is_some());
    assert!(timezone::offset(k, 2556143999).is_some());
    assert_eq!(timezone::offset(k, 1577836799), None);
    assert_eq!(timezone::offset(k, 2556144000), None);
}

#[test]
fn unpaired_valid_utc_cannot_keep_pps_locked_and_new_message_phase_reacquires() {
    use pico_time_core::timing::Quality;

    let mut c = locked(120);
    for n in 121..=129 {
        let t = n * 1_000_000_000;
        c.pulse(t);
        // Receiver continues to emit valid calendar data, but its UART phase
        // moved outside the learned window. It cannot renew PPS association.
        assert!(!c.fix(1_790_000_000 + n as i64, t + 180_000_000, t + 185_000_000));
        c.rtc_edge(t + 300_000_000);
    }
    c.pulse(130_000_000_000);
    c.rtc_edge(130_300_000_000);
    let t = 131_000_000_000;
    c.pulse(t);
    c.rtc_edge(t + 300_000_000);
    assert!(c.gps_message_fresh(t + 400_000_000));
    assert!(c.pps_present(t + 400_000_000));
    assert!(!c.gps_locked(t + 400_000_000));
    assert_eq!(c.source_quality(t + 1_000_000_000), Quality::RtcSqw);
    for n in 132..=142 {
        let t = n * 1_000_000_000;
        c.pulse(t);
        assert!(c.fix(1_790_000_000 + n as i64, t + 180_000_000, t + 185_000_000));
        c.rtc_edge(t + 300_000_000);
    }
    assert!(c.gps_locked(142_500_000_000));
    assert_eq!(c.message_phase.average_us, 180_000);
    assert_eq!(c.stratum(142_500_000_000), 1);
}
