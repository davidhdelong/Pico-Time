use pico_time_core::{
    clock::Clock,
    ntp::{self, Admission, RequestGate},
};

#[test]
fn malformed_packets_do_not_consume_the_c_twenty_per_second_quota() {
    let mut gate = RequestGate::new(20);
    let mut request = [0u8; 48];
    request[0] = 0x23;
    for i in 0..20 {
        assert_eq!(gate.admit(&request[..47], i), Admission::Malformed);
        assert_eq!(gate.admit(&request, i), Admission::Accepted);
    }
    assert_eq!(gate.admit(&request, 999_999_999), Admission::Limited);
    request[0] = 0x24;
    assert_eq!(gate.admit(&request, 1_000_000_000), Admission::Malformed);
    request[0] = 0x1b;
    for _ in 0..20 {
        assert_eq!(gate.admit(&request, 1_000_000_000), Admission::Accepted);
    }
    assert_eq!(gate.admit(&request, 1_000_000_001), Admission::Limited);
    // A monotonic-counter restart cannot wedge the limiter.
    assert_eq!(gate.admit(&request, 5), Admission::Accepted);
    assert_eq!(RequestGate::new(0).admit(&request, 0), Admission::Limited);
}

#[test]
fn extension_bytes_preserve_the_48_byte_reply_and_origin() {
    let mut request = [0xa5; 1200];
    request[0] = 0x23;
    let mut gate = RequestGate::new(20);
    assert_eq!(gate.admit(&request, 0), Admission::Accepted);
    let reply = ntp::reply(&request, &Clock::new(), 1, 2).unwrap();
    assert_eq!(&reply[24..32], &request[40..48]);
    assert_eq!(reply.len(), 48);
    for version in 0..8 {
        for mode in 0..8 {
            request[0] = version << 3 | mode;
            assert_eq!(
                ntp::valid_request(&request),
                [3, 4].contains(&version) && mode == 3
            );
        }
    }
}
