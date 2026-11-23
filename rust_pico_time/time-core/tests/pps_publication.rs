use pico_time_core::{clock::Clock, indicators::Indicators, ntp};
const BASE: i64 = 1_790_000_000;
fn acquired() -> Clock {
    let mut c = Clock::new();
    c.physical_bounds_required = true;
    for n in 1..=120 {
        let edge = n * 1_000_000_000;
        c.pulse(edge);
        c.pps_bracket_at(edge - 5000, edge + 6000, edge + 5000);
        assert!(c.fix(BASE + n as i64, edge + 20_000_000, edge + 100_000_000));
    }
    assert_eq!(c.trusted_pps, 120_000_000_000);
    c
}
fn packet(c: &Clock, t: u64) -> [u8; 48] {
    let mut r = [0; 48];
    r[0] = 0x23;
    ntp::reply(&r, c, t, t + 1000).unwrap()
}
#[test]
fn pio_before_gpio_keeps_the_previous_reference_until_the_bound_arrives() {
    let mut c = acquired();
    let edge = 121_000_000_000;
    c.pulse(edge);
    assert!(c.pps_bound_pending());
    assert_eq!(c.trusted_pps, 120_000_000_000);
    let mut previous = c.utc_ns(edge).unwrap();
    for delay in [1000, 50_000, 200_000, 900_000] {
        let p = packet(&c, edge + delay);
        assert_eq!(p[1], 1);
        assert_eq!(
            u32::from_be_bytes(p[16..20].try_into().unwrap()),
            (BASE + 120 + 2_208_988_800) as u32
        );
        let now = c.utc_ns(edge + delay).unwrap();
        assert!(now >= previous);
        previous = now;
    }
    let led = Indicators::snapshot(&c, edge + 900_000);
    assert!(led.on);
    c.pps_bracket_at(edge - 5000, edge + 1_001_000, edge + 1_000_000);
    assert!(!c.pps_bound_pending());
    assert_eq!(c.trusted_pps, edge);
    assert_eq!(packet(&c, edge + 1_001_000)[1], 1);
    assert!(c.utc_ns(edge + 1_001_000).unwrap() >= previous);
    assert_eq!(Indicators::snapshot(&c, edge + 1_001_000).on, led.on);
}
#[test]
fn gpio_before_pio_publishes_without_a_quality_gap() {
    let mut c = acquired();
    let edge = 121_000_000_000;
    c.pps_bracket_at(edge - 5000, edge + 6000, edge + 5000);
    assert_eq!(c.trusted_pps, 120_000_000_000);
    c.pulse(edge);
    assert_eq!(c.trusted_pps, edge);
    assert_eq!(packet(&c, edge + 10_000)[1], 1);
}
#[test]
fn missing_expired_and_wrong_edge_bounds_cannot_bless_a_new_reference() {
    let mut c = acquired();
    let edge = 121_000_000_000;
    c.pulse(edge);
    c.pps_bracket_at(edge + 600_000_000, edge + 600_006_000, edge + 600_005_000);
    assert_eq!(c.trusted_pps, 120_000_000_000);
    assert_eq!(packet(&c, edge + 600_010_000)[1], 16);
    c.tick(edge + 1_600_000_000);
    c.pps_bracket_at(edge - 5000, edge + 6000, edge + 1_700_000_000);
    assert_eq!(c.trusted_pps, 120_000_000_000);
    assert_eq!(packet(&c, edge + 1_700_001_000)[1], 16);
}
#[test]
fn capture_and_uart_faults_cancel_pending_publication() {
    for capture in [false, true] {
        let mut c = acquired();
        let edge = 121_000_000_000;
        c.pulse(edge);
        if capture {
            c.capture_fault();
        } else {
            c.message_fault();
        }
        let previous = c.trusted_pps;
        c.pps_bracket_at(edge - 5000, edge + 6000, edge + 5000);
        assert_eq!(c.trusted_pps, previous);
    }
    let mut c = acquired();
    let edge = 121_000_300_000;
    c.pulse(edge); // interval rejected by the C median/MAD servo
    c.pps_bracket_at(edge - 5000, edge + 6000, edge + 5000);
    assert_eq!(c.trusted_pps, 120_000_000_000);
}
#[test]
fn cold_precision_waits_for_a_bound_and_future_estimates_wait_for_time() {
    let mut c = Clock::new();
    c.physical_bounds_required = true;
    for n in 1..=120 {
        let edge = n * 1_000_000_000;
        c.pulse(edge);
        assert!(c.fix(BASE + n as i64, edge + 20_000_000, edge + 100_000_000));
    }
    assert_eq!(c.trusted_pps, 0);
    assert_eq!(packet(&c, 120_200_000_000)[1], 16);
    c.pps_bracket_at(119_999_995_000, 120_000_006_000, 120_200_000_000);
    assert_eq!(c.trusted_pps, 120_000_000_000);
    let edge = 121_000_000_000;
    c.pulse_at(edge, edge - 2000);
    c.pps_bracket_at(edge - 5000, edge - 1000, edge - 2000);
    assert_eq!(c.trusted_pps, 120_000_000_000);
    assert_eq!(packet(&c, edge - 1000)[1], 1);
    c.tick(edge + 1000);
    assert_eq!(c.trusted_pps, edge);
    assert_eq!(packet(&c, edge + 10_000)[1], 1);
}
