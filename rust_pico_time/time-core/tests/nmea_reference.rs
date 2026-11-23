use pico_time_core::gnss::Navigation;
fn sentence(body: &str) -> String {
    let c = body.bytes().fold(0, |a, b| a ^ b);
    format!("${body}*{c:02X}")
}
extern "C" {
    fn navigation_reference_reset();
    fn navigation_reference_step(
        line: *mut u8,
        view: *mut u8,
        used: *mut u8,
        fix: *mut u8,
        dop: *mut f32,
    ) -> bool;
}
#[test]
fn c_gsa_gsv_talker_counts_dops_and_retention_match() {
    let mut rust = Navigation::new();
    unsafe { navigation_reference_reset() };
    for talker in ["GP", "GL", "GA", "GB", "BD", "GQ", "GN", "ZZ"] {
        for total in [0, 1, 12, 28, 99, 255] {
            for body in [
                format!("{talker}GSV,3,1,{total},01,12,234,40"),
                format!("{talker}GSA,A,3,01,03,,08,09,,,,,,,,1.7,0.8,1.5"),
                format!("{talker}GSA,A,2,,,,,,,,,,,,,NaN,inf,1.5z"),
                format!("{talker}GSA,A,1,,,,,,,,,,,,,,,"),
                format!("{talker}GSA,A,1"),
                format!(
                    "{talker}GSV,1,1,{total},01,12,234,40,02,12,234,40,03,12,234,40,04,12,234,40,1"
                ),
            ] {
                let text = sentence(&body);
                let mut c = text.as_bytes().to_vec();
                c.push(0);
                let (mut view, mut used, mut fix, mut dop) = ([0; 6], [0; 6], [0; 6], [0.; 3]);
                let ok = unsafe {
                    navigation_reference_step(
                        c.as_mut_ptr(),
                        view.as_mut_ptr(),
                        used.as_mut_ptr(),
                        fix.as_mut_ptr(),
                        dop.as_mut_ptr(),
                    )
                };
                assert_eq!(rust.apply(text.as_bytes()), ok, "{body}");
                assert_eq!(
                    (rust.in_view, rust.used, rust.fix_type),
                    (view, used, fix),
                    "{body}"
                );
                assert_eq!([rust.pdop, rust.hdop, rust.vdop], dop, "{body}");
            }
        }
    }
}
#[test]
fn invalid_checksum_and_unrelated_sentences_cannot_replace_navigation() {
    let mut n = Navigation::new();
    assert!(n.apply(sentence("GPGSV,1,1,12").as_bytes()));
    let mut bad = sentence("GPGSV,1,1,99").into_bytes();
    bad[8] ^= 1;
    assert!(!n.apply(&bad));
    assert_eq!(n.in_view[0], 12);
    assert!(!n.apply(sentence("GPRMC,123456,A,,,,,0,0,201126,,,A").as_bytes()));
    assert!(!n.apply(sentence("GPGSV,1").as_bytes()));
    assert_eq!(n.in_view[0], 12);
}
