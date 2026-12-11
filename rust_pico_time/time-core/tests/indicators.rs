use pico_time_core::{
    clock::Clock,
    indicators::{Indicators, Mode},
    NS,
};

fn clock(epoch: i64) -> Clock {
    let mut c = Clock::new();
    for n in 1..=120u64 {
        let p = n * NS as u64;
        c.pulse(p);
        assert!(c.fix(epoch + n as i64, p + 20_000_000, p + 100_000_000));
        c.rtc_edge(p + 300_000_000);
    }
    c
}

#[test]
fn utc_phase_is_common_to_led_and_colon_not_boot_or_uart_time() {
    for epoch in [1_790_000_000, 1_790_000_001] {
        let mut c = clock(epoch);
        for n in 121..=130u64 {
            let edge = n * NS as u64;
            c.pulse(edge);
            // NAV/RMC has not arrived yet: use the hardware edge's next UTC label.
            let at_edge = Indicators::snapshot(&c, edge + 1_000);
            assert_eq!(at_edge.mode, Mode::Pps);
            assert_eq!(at_edge.utc_seconds, Some(epoch + n as i64));
            assert_eq!(at_edge.on, (epoch + n as i64) & 1 != 0);
            assert_eq!(at_edge.digits(0)[1] & 0x80 != 0, at_edge.on);
            assert!(c.fix(epoch + n as i64, edge + 20_000_000, edge + 200_000_000));
            // A UART completion or periodic refresh must not create another blink.
            assert_eq!(Indicators::snapshot(&c, edge + 800_000_000).on, at_edge.on);
        }
    }
}

#[test]
fn rtc_fallback_is_solid_then_off_on_loss_or_expiry() {
    let mut c = clock(1_790_000_000);
    for n in 121..=130u64 {
        c.rtc_edge(n * NS as u64 + 300_000_000);
    }
    let rtc = Indicators::snapshot(&c, 130_500_000_000);
    assert_eq!(rtc.mode, Mode::Rtc);
    assert!(rtc.on);
    assert_ne!(rtc.digits(0)[1] & 0x80, 0);
    let expired = Indicators::snapshot(&c, 133_000_000_000);
    assert_eq!(expired.mode, Mode::Off);
    assert!(!expired.on);
    assert_eq!(expired.digits(0)[1] & 0x80, 0);
    assert!(expired.utc_seconds.is_some()); // C still offers coarse GPS calendar time.
    c.capture_fault();
    assert_eq!(Indicators::snapshot(&c, 133_000_000_000).mode, Mode::Off);
}

#[test]
fn acquire_recover_and_local_timezone_do_not_invert_phase() {
    let mut c = Clock::new();
    assert_eq!(Indicators::snapshot(&c, 0).mode, Mode::Off);
    c = clock(1_790_000_001);
    let s = Indicators::snapshot(&c, 120_500_000_000);
    for offset in [-21600, 0, 19800, 20700] {
        assert_eq!(s.digits(offset)[1] & 0x80 != 0, s.on);
    }
    c.capture_fault();
    assert_eq!(Indicators::snapshot(&c, 120_600_000_000).mode, Mode::Rtc);
    assert!(Indicators::snapshot(&c, 120_600_000_000).on);
    // Fresh acquisition is tied to UTC parity, never a reset-to-false toggle.
    for n in 121..=140u64 {
        let p = n * NS as u64;
        c.pulse(p);
        assert!(c.fix(1_790_000_001 + n as i64, p + 20_000_000, p + 100_000_000));
    }
    assert!(Indicators::snapshot(&c, 140_500_000_000).on);
}

#[test]
fn missed_notifications_use_latest_captured_epoch_and_minute() {
    let c = clock(1_790_035_080); // At n=120: an exact UTC minute.
    let snapshot = Indicators::snapshot(&c, 120_700_000_000);
    assert_eq!(snapshot.utc_seconds.unwrap() % 60, 0);
    assert_eq!(snapshot.digits(0)[1] & 0x80 != 0, snapshot.on);
}

#[test]
fn configured_reference_timeouts_control_led_and_rtc_fallback() {
    let mut c = clock(1_790_000_001);
    c.reference_policy.pps_timeout_ns = 1_100_000_000;
    c.reference_policy.sqw_timeout_ns = 1_600_000_000;
    assert!(c.pps_present(121_099_999_999));
    assert_eq!(Indicators::snapshot(&c, 121_099_999_999).mode, Mode::Pps);
    assert!(!c.pps_present(121_100_000_000));
    assert_eq!(Indicators::snapshot(&c, 121_100_000_000).mode, Mode::Rtc);
    assert_eq!(Indicators::snapshot(&c, 121_900_000_000).mode, Mode::Off);

    c.reference_policy.gps_message_timeout_ns = 500_000_000;
    assert!(c.gps_message_fresh(120_600_000_000));
    assert!(!c.gps_message_fresh(120_600_000_001));
    assert!(!c.raw_pps_locked(120_600_000_001));
}

#[test]
fn configured_recovery_requires_contiguous_qualified_pulses() {
    let mut c = Clock::new();
    c.reference_policy.recovery_good_pulses = 7;
    let mut saw_six = false;
    for n in 1..=30u64 {
        let p = n * NS as u64;
        c.pulse(p);
        assert!(c.fix(1_790_000_000 + n as i64, p + 20_000_000, p + 100_000_000));
        if c.recovery.good_pulses == 6 {
            saw_six = true;
            assert!(!c.gps_locked(p + 100_000_000));
        }
        if c.gps_locked(p + 100_000_000) {
            assert!(saw_six);
            assert_eq!(c.recovery.good_pulses, 7);
            return;
        }
    }
    panic!("PPS did not qualify after the configured recovery interval");
}
