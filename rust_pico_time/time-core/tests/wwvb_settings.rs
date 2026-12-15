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
        "Bench network\nWPA2_AES\nAmerica/Chicago\n10.251.0.11"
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
