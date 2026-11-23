use pico_time_core::gnss;
fn line(body: &str) -> String {
    let checksum = body.bytes().fold(0, |a, b| a ^ b);
    format!("${body}*{checksum:02X}\r")
}
#[test]
fn gga_quality_satellites_position_and_negative_altitude() {
    let sentence = line("GNGGA,123456.00,3005.562,N,09343.194,W,1,12,0.7,-5.2,M,0,M,,");
    let g = gnss::gga(sentence.as_bytes()).unwrap();
    assert_eq!((g.fix_quality, g.satellites), (1, 12));
    assert_eq!((g.hdop, g.altitude_m), (0.7, -5.2));
    assert!(g.position_valid);
    assert_eq!((g.lat_e7, g.lon_e7), (300_927_000, -937_199_000));
    let g = gnss::gga(line("GPGGA,123456,,,,,0,00,,,M,0,M,,").as_bytes()).unwrap();
    assert_eq!(
        (g.fix_quality, g.satellites, g.hdop, g.altitude_m),
        (0, 0, -1., -1.)
    );
    assert!(!g.position_valid);
}
#[test]
fn malformed_navigation_stays_finite_and_never_changes_utc_validity() {
    for value in ["NaN", "inf", "-inf", "1e99", "0.7z", ""] {
        let g = gnss::gga(
            line(&format!(
                "GPGGA,123456,3005.562,N,09343.194,W,1,12,{value},{value},M,0,M,,"
            ))
            .as_bytes(),
        )
        .unwrap();
        assert_eq!((g.hdop, g.altitude_m), (-1., -1.));
    }
    for (quality, satellites) in [("9", "12"), ("1", "100"), ("-1", "12"), ("1", "x")] {
        assert!(gnss::gga(
            line(&format!(
                "GPGGA,123456,,,,,{quality},{satellites},0.7,0,M,0,M,,"
            ))
            .as_bytes()
        )
        .is_none());
    }
    let r = gnss::rmc(line("GPRMC,123456.20,A,,,,,0,0,201126,,,A").as_bytes()).unwrap();
    assert!(!r.position_valid);
    assert_eq!(
        r.epoch,
        pico_time_core::epoch(2026, 11, 20, 12, 34, 56).unwrap()
    );
    assert!(gnss::rmc(line("GPRMC,123456.bad,A,,,,,0,0,201126,,,A").as_bytes()).is_none());
    let mut corrupt = line("GPGGA,123456,,,,,1,12,0.7,0,M,0,M,,").into_bytes();
    corrupt[10] ^= 1;
    assert!(gnss::gga(&corrupt).is_none());
}
