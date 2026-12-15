use pico_time_core::{network_time::{self, Anchor, Clock, Source}, NS};

fn put_timestamp(packet: &mut [u8], offset: usize, utc: u64, fraction: u32) {
    packet[offset..offset + 4].copy_from_slice(&((utc + 2_208_988_800) as u32).to_be_bytes());
    packet[offset + 4..offset + 8].copy_from_slice(&fraction.to_be_bytes());
}

#[test]
fn accepts_matched_response_and_unfolds_the_ntp_era() {
    let cookie = [42; 8];
    assert_eq!(&network_time::request(cookie)[40..48], &cookie);
    for utc in [1_800_000_000, 2_100_000_000] {
        let mut packet = [0; 48];
        packet[0] = 0x24;
        packet[1] = 1;
        packet[24..32].copy_from_slice(&cookie);
        put_timestamp(&mut packet, 32, utc, 0);
        put_timestamp(&mut packet, 40, utc, 1 << 29);
        assert_eq!(network_time::reply(&packet, cookie, 225_000_000),
                   Some(utc as i64 * NS + 175_000_000));
        assert_eq!(network_time::reply(&packet, [0; 8], 225_000_000), None);
        assert_eq!(network_time::reply(&packet, cookie, 100_000_000), None);
        assert_eq!(network_time::reply(&packet, cookie, 251_000_000), None);
        packet[1] = 0;
        assert_eq!(network_time::reply(&packet, cookie, 225_000_000), None);
        packet[1] = 1;
        packet[0] = 0xe4;
        assert_eq!(network_time::reply(&packet, cookie, 225_000_000), None);
    }
}

#[test]
fn only_a_fresh_verified_rtc_can_supply_holdover() {
    let mut clock = Clock::default();
    let at = 100 * NS as u64;
    let utc = 1_800_000_000 * NS;
    clock.rtc = Some(Anchor { mono_ns: at, utc_ns: utc });
    assert!(matches!(clock.select(at), (Source::RtcOnly, Some(_))));
    clock.ntp = Some(Anchor { mono_ns: at - 70 * NS as u64, utc_ns: utc - 70 * NS });
    assert!(matches!(clock.select(at), (Source::RtcOnly, Some(_))));
    clock.rtc_verified = true;
    assert!(matches!(clock.select(at), (Source::Holdover, Some(_))));
    assert!(matches!(clock.select(at + 3 * NS as u64), (Source::Unavailable, None)));
    clock.rtc = Some(Anchor { mono_ns: at + 86_400 * NS as u64, utc_ns: utc + 86_400 * NS });
    assert!(matches!(clock.select(at + 86_400 * NS as u64), (Source::RtcOnly, Some(_))));
    clock.ntp = Some(Anchor { mono_ns: at, utc_ns: utc });
    assert!(matches!(clock.select(at + NS as u64), (Source::Ntp, Some(_))));
}
