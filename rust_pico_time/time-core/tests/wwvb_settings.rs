use pico_time_core::wwvb_settings::{decode, encode, Settings};

const INITIAL: &[u8] = b"Bench network\nWPA2_AES\nexample-pass\nAmerica/Chicago\n10.251.0.11";

#[test]
fn verified_record_preserves_all_fields_and_rejects_torn_writes() {
    let settings = Settings::parse(INITIAL, None).unwrap();
    let record = encode(7, &settings).unwrap();
    let (seq, restored) = decode(&record).unwrap();
    assert_eq!(seq, 7);
    assert!(restored == settings);
    for page in 0..6 {
        let mut torn = record;
        torn[page * 32] ^= 1;
        assert!(decode(&torn).is_none());
    }
    let mut public = String::new();
    restored.public(&mut public).unwrap();
    assert_eq!(
        public,
        "Bench network\nWPA2_AES\nAmerica/Chicago\n10.251.0.11\nsqw"
    );
}

#[test]
fn password_reuse_requires_matching_network_and_security() {
    let settings = Settings::parse(INITIAL, None).unwrap();
    let update = b"Bench network\nWPA2_AES\n\nUTC\n10.251.0.12";
    let next = Settings::parse(update, Some(&settings)).unwrap();
    assert_eq!(next.wifi.password, "example-pass");
    assert_eq!(next.zone, 0);
    assert!(Settings::parse(
        b"Other network\nWPA2_AES\n\nUTC\n10.251.0.12",
        Some(&settings)
    )
    .is_none());
    assert!(Settings::parse(b"Other network\nOPEN\n\nInvalid/Zone\n10.251.0.12", None).is_none());
    assert!(Settings::parse(b"Other network\nOPEN\n\nUTC\n224.0.0.1", None).is_none());
}

#[test]
fn prioritized_servers_round_trip_and_single_server_records_migrate() {
    let mut old = [0; 192];
    old[..4].copy_from_slice(b"WWC1");
    old[4..8].copy_from_slice(&7u32.to_le_bytes());
    old[8] = INITIAL.len() as u8;
    old[9..9 + INITIAL.len()].copy_from_slice(INITIAL);
    old[188..].copy_from_slice(&0xa465_6eefu32.to_le_bytes());
    let (_, legacy) = decode(&old).unwrap();
    assert_eq!(
        legacy.servers.as_slice(),
        &[core::net::Ipv4Addr::new(10, 251, 0, 11)]
    );

    let multiple = Settings::parse(
        b"Bench network\nWPA2_AES\n\nAmerica/Chicago\n10.251.0.11, 10.251.0.9,10.251.0.12",
        Some(&legacy),
    )
    .unwrap();
    assert_eq!(multiple.servers.len(), 3);
    assert!(decode(&encode(8, &multiple).unwrap()).unwrap().1 == multiple);
    assert!(Settings::parse(b"Bench\nOPEN\n\nUTC\n10.251.0.11,10.251.0.11", None).is_none());
    assert!(Settings::parse(
        b"Bench\nOPEN\n\nUTC\n10.0.0.1,10.0.0.2,10.0.0.3,10.0.0.4",
        None
    )
    .is_none());
}


#[test]
fn rtc_input_round_trips_and_older_settings_keep_the_current_selection() {
    use pico_time_core::wwvb_settings::RtcInput;
    let body = b"Bench\nOPEN\n\nAmerica/Chicago\n10.251.0.11";
    let settings = Settings::parse(b"Bench\nOPEN\n\nAmerica/Chicago\n10.251.0.11\n32k", None).unwrap();
    let (_, restored) = decode(&encode(12, &settings).unwrap()).unwrap();
    assert_eq!(restored.rtc_input, RtcInput::Clock32k);
    assert_eq!(Settings::parse(body, Some(&restored)).unwrap().rtc_input, RtcInput::Clock32k);
    assert_eq!(Settings::parse(body, None).unwrap().rtc_input, RtcInput::Sqw);
}
