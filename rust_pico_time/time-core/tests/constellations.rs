use pico_time_core::{
    constellation::*,
    gnss::Ubx,
    http_request::{Decoder, Route},
    ubx::Event,
};

#[test]
fn l76k_preserves_documented_pcas_mode_and_rejects_unsupported_bits() {
    assert_eq!(l76k_command(GPS), Some("PCAS04,1"));
    assert_eq!(l76k_command(BEIDOU | GLONASS), Some("PCAS04,6"));
    assert_eq!(l76k_command(L76K_SUPPORTED), Some("PCAS04,7"));
    for invalid in [0, QZSS, GPS | GALILEO, GPS | SBAS] {
        assert_eq!(l76k_command(invalid), None);
    }
}

#[test]
fn f10_gps_only_explicitly_disables_other_systems_and_keeps_utc_pulse() {
    let payload = f10_payload(GPS).unwrap();
    assert_eq!(&payload[..4], &[0, 1, 0, 0]);
    let items: Vec<_> = payload[4..]
        .chunks_exact(5)
        .map(|data| (u32::from_le_bytes(data[..4].try_into().unwrap()), data[4]))
        .collect();
    assert_eq!(
        items,
        [
            (0x1031001f, 1),
            (0x10310022, 0),
            (0x10310021, 0),
            (0x10310024, 0),
            (0x10310020, 0),
            (0x10310026, 0),
            (0x2005000c, 0),
        ]
    );
    assert!(f10_payload(GALILEO | BEIDOU).is_some());
    assert!(f10_payload(F10_SUPPORTED).is_some());
    for invalid in [0, SBAS, GPS | GLONASS, BEIDOU | NAVIC, GALILEO | QZSS] {
        assert!(f10_payload(invalid).is_none());
    }
}

#[test]
fn ubx_reports_only_checksum_valid_configuration_acknowledgements() {
    for id in [0, 1] {
        let mut frame = vec![0xb5, 0x62, 5, id, 2, 0, 6, 0x8a];
        let (a, b) = frame[2..].iter().fold((0u8, 0u8), |(a, b), &byte| {
            let a = a.wrapping_add(byte);
            (a, b.wrapping_add(a))
        });
        frame.extend([a, b]);
        let mut parser = Ubx::new();
        let events: Vec<_> = frame
            .iter()
            .filter_map(|&byte| parser.feed_event(byte))
            .collect();
        assert_eq!(
            events,
            [Event::Ack {
                accepted: id == 1,
                class: 6,
                id: 0x8a
            }]
        );
        frame[9] ^= 1;
        assert!(
            frame
                .into_iter()
                .all(|byte| parser.feed_event(byte).is_none())
        );
    }
}

#[test]
fn constellation_route_rejects_out_of_range_syntax_and_other_methods() {
    for (line, expected) in [
        ("PUT /api/gnss/1 HTTP/1.1", Route::Constellations(GPS)),
        (
            "PUT /api/gnss/43 HTTP/1.0",
            Route::Constellations(GPS | BEIDOU | GALILEO | SBAS),
        ),
        ("PUT /api/gnss/256 HTTP/1.1", Route::BadRequest),
        ("PUT /api/gnss/-1 HTTP/1.1", Route::BadRequest),
        ("PUT /api/gnss/1/2 HTTP/1.1", Route::BadRequest),
        ("GET /api/gnss/1 HTTP/1.1", Route::NotFound),
    ] {
        let frame = format!("{line}\r\nHost: pico\r\n\r\n");
        assert_eq!(Decoder::new().feed(frame.as_bytes()), Some(expected));
    }
}
