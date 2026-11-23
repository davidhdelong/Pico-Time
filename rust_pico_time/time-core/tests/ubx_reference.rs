use pico_time_core::{
    gnss::Ubx,
    ubx::{self, Event, NavPvt, NavSat, TimTp},
};
#[repr(C)]
struct Frame {
    class: u8,
    id: u8,
    len: u16,
    payload: [u8; 1024],
    first_byte_ns: u64,
}
#[repr(C)]
struct Parser {
    state: u8,
    class: u8,
    id: u8,
    len: u16,
    index: u16,
    payload: [u8; 1024],
    a: u8,
    b: u8,
    rx_a: u8,
    rx_b: u8,
    first_byte_ns: u64,
}
extern "C" {
    fn ubx_decode_nav_pvt(frame: *const Frame, out: *mut NavPvt) -> bool;
    fn ubx_decode_nav_sat(frame: *const Frame, out: *mut NavSat) -> bool;
    fn ubx_decode_tim_tp(frame: *const Frame, out: *mut TimTp) -> bool;
    fn ubx_parser_init(parser: *mut Parser);
    fn ubx_parser_feed(parser: *mut Parser, byte: u8, time: u64, out: *mut Frame) -> bool;
}
fn frame(class: u8, id: u8, p: &[u8]) -> Frame {
    let mut frame = Frame {
        class,
        id,
        len: p.len() as u16,
        payload: [0; 1024],
        first_byte_ns: 0,
    };
    frame.payload[..p.len()].copy_from_slice(p);
    frame
}
fn wire(class: u8, id: u8, p: &[u8]) -> Vec<u8> {
    let mut v = vec![0xb5, 0x62, class, id];
    v.extend((p.len() as u16).to_le_bytes());
    v.extend(p);
    let (mut a, mut b) = (0u8, 0u8);
    for &c in &v[2..] {
        a = a.wrapping_add(c);
        b = b.wrapping_add(a);
    }
    v.extend([a, b]);
    v
}
#[test]
fn payload_decoders_match_c_for_all_lengths_and_random_fields() {
    let mut seed = 1u64;
    for length in 0..=1024 {
        let mut p = vec![0; length];
        for b in &mut p {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            *b = (seed >> 32) as u8;
        }
        if length >= 8 {
            p[5] = ((length - 8) / 12).min(255) as u8;
        }
        let f = frame(1, 7, &p);
        let mut decoded = NavPvt::default();
        assert_eq!(NavPvt::decode(&p).is_some(), unsafe {
            ubx_decode_nav_pvt(&f, &mut decoded)
        });
        if let Some(r) = NavPvt::decode(&p) {
            assert_eq!(r, decoded);
        }
        let f = frame(1, 0x35, &p);
        let mut decoded = NavSat::default();
        assert_eq!(NavSat::decode(&p).is_some(), unsafe {
            ubx_decode_nav_sat(&f, &mut decoded)
        });
        if let Some(r) = NavSat::decode(&p) {
            assert_eq!(r, decoded);
        }
        let f = frame(0x0d, 1, &p);
        let mut decoded = TimTp::default();
        assert_eq!(TimTp::decode(&p).is_some(), unsafe {
            ubx_decode_tim_tp(&f, &mut decoded)
        });
        if let Some(r) = TimTp::decode(&p) {
            assert_eq!(r, decoded);
        }
    }
    let mut malformed = vec![0; 20];
    malformed[5] = 2;
    assert!(NavSat::decode(&malformed).is_none());
}

#[test]
fn parser_matches_c_checksum_noise_and_full_1024_byte_payload() {
    let mut stream = vec![0, 0xb5, 0, 0xb5, 0xb5];
    for (class, id, len) in [
        (1, 7, 92),
        (1, 0x35, 1024),
        (0x0d, 1, 16),
        (4, 5, 0),
        (1, 7, 93),
        (4, 5, 1025),
    ] {
        let mut p = vec![0; len];
        if len >= 8 {
            p[5] = ((len - 8) / 12) as u8;
        }
        let good = wire(class, id, &p);
        for position in [2, 3, 4, 5, good.len() - 2, good.len() - 1] {
            let mut corrupt = good.clone();
            corrupt[position] ^= 0x80;
            stream.extend(corrupt);
        }
        stream.extend(good);
        stream.extend([0, 0xb5, 0, 0xb5, 0xb5, 0x62, 1, 2, 0xff, 0xff]);
    }
    // All fields of these C structs are integers/byte arrays, so zero is valid.
    let mut c: Parser = unsafe { core::mem::zeroed() };
    unsafe { ubx_parser_init(&mut c) };
    let mut rust = Ubx::new();
    let mut first = 0;
    for (i, byte) in stream.into_iter().enumerate() {
        let time = (i as u64 + 1) * 10_000;
        if rust.header_pending() && byte == 0xb5 {
            first = time;
        }
        let r = rust.feed_event(byte);
        let mut f = frame(0, 0, &[]);
        let ready = unsafe { ubx_parser_feed(&mut c, byte, time, &mut f) };
        assert_eq!(r.is_some(), ready, "byte {i}");
        if let Some(r) = r {
            assert_eq!(first, f.first_byte_ns);
            assert_eq!(r, ubx::decode(f.class, f.id, &f.payload[..f.len as usize]));
        }
    }
}

#[test]
fn valid_utc_survives_position_loss_and_fractional_metadata() {
    let mut p = NavPvt {
        year: 2026,
        month: 11,
        day: 20,
        valid: 7,
        flags: 1,
        fix_type: 3,
        nano: 900_000_000,
        latitude_1e7: i32::MAX,
        ..NavPvt::default()
    };
    let f = p.fix().unwrap();
    assert!(!f.position_valid);
    assert_eq!(f.epoch, 1_795_132_800);
    p.nano = i32::MIN;
    p.fix_type = 5;
    assert!(p.fix().is_some());
    p.valid = 3;
    assert!(p.fix().is_none());
    p.valid = 7;
    p.flags = 0;
    assert!(p.fix().is_none());
    p.flags = 1;
    p.sec = 60;
    assert!(p.fix().is_none());
    assert!(matches!(
        ubx::decode(0x0d, 1, &[0; 16]),
        Event::TimePulse(_)
    ));
}
