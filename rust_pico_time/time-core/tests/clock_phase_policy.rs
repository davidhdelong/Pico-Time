use pico_time_core::{
    clock::Clock,
    indicators::{Indicators, Mode},
};
const BASE: i64 = 1_790_000_000;
fn fix(c: &mut Clock, n: u64, delay: u64) -> bool {
    c.fix(
        BASE + n as i64,
        n * 1_000_000_000 + delay,
        n * 1_000_000_000 + delay + 5_000_000,
    )
}
fn acquired() -> Clock {
    let mut c = Clock::new();
    for n in 1..=80 {
        c.pulse(n * 1_000_000_000);
        assert!(fix(&mut c, n, 180_000_000));
    }
    assert!(c.gps_locked(80_500_000_000));
    c
}
#[test]
fn delayed_sentences_cannot_bootstrap_or_replace_the_integer_epoch() {
    let mut c = Clock::new();
    for n in 1..=20 {
        c.pulse(n * 1_000_000_000);
        assert!(!fix(&mut c, n, 700_000_000));
        assert_eq!(c.stratum(n * 1_000_000_000 + 800_000_000), 16);
    }
    assert_eq!(c.message_phase.samples, 0);
    assert_eq!(c.fixes, 0);
    for n in 21..=80 {
        c.pulse(n * 1_000_000_000);
        assert!(fix(&mut c, n, 180_000_000));
    }
    assert_eq!(
        (c.message_phase.average_us, c.message_phase.window_us),
        (180_000, 20_000)
    );
    c.pulse(81_000_000_000);
    // Even a plausible calendar must not change phase/epoch when its delivery
    // falls outside the learned residual window.
    assert!(!c.fix(BASE + 381, 81_700_000_000, 81_705_000_000));
    assert_eq!(c.pps_epoch(), Some(BASE + 81));
    assert_eq!(c.stratum(81_800_000_000), 1);
    c.pulse(82_000_000_000);
    assert!(fix(&mut c, 82, 180_000_000));
    assert!(c.gps_locked(82_500_000_000)); // one rejected sentence is not PPS loss
    assert_eq!(c.pps_epoch(), Some(BASE + 82));
}
#[test]
fn uart_loss_coasts_pps_then_expires_and_relearns_changed_delivery() {
    let mut c = acquired();
    for n in 81..=90 {
        c.pulse(n * 1_000_000_000);
        assert_eq!(c.pps_epoch(), Some(BASE + n as i64));
        assert_eq!(c.stratum(n * 1_000_000_000 + 50_000_000), 1);
    }
    c.pulse(91_000_000_000);
    assert_eq!(c.trusted_pps, 90_000_000_000);
    assert_eq!(c.stratum(91_200_000_000), 1); // remaining trusted-edge grace
    assert_eq!(Indicators::snapshot(&c, 91_200_000_000).mode, Mode::Off);
    assert_eq!(c.stratum(91_600_000_000), 16);
    assert_eq!(c.message_phase.samples, 0);
    for n in 92..=110 {
        c.pulse(n * 1_000_000_000);
        assert!(fix(&mut c, n, 50_000_000));
    }
    assert_eq!(c.message_phase.average_us, 50_000);
    assert_eq!(c.stratum(110_500_000_000), 1);
}
#[test]
fn raw_led_phase_survives_interval_rejection_without_trusting_that_pulse() {
    let mut c = acquired();
    c.pulse(81_000_300_000);
    let i = Indicators::snapshot(&c, 81_200_000_000);
    assert_eq!(i.mode, Mode::Pps);
    assert!(i.on);
    assert!(!c.recovery.locked);
    assert_eq!(c.trusted_pps, 80_000_000_000);
    assert_eq!(c.stratum(81_200_000_000), 1);
    assert_eq!(c.stratum(81_600_000_000), 16);
    // C LED still indicates raw UTC/PPS even after the older precision source
    // expires; without RTC, the colon follows coarse acquisition policy.
    let i = Indicators::snapshot(&c, 81_600_000_000);
    assert_eq!(i.mode, Mode::Pps);
    assert!(i.on);
    assert!(!i.colon_on);
}
#[test]
fn capture_fault_retains_rate_but_clears_anchor_phase_and_trusted_edge() {
    let mut c = acquired();
    let period = c.pps_period_ns();
    c.capture_fault();
    assert_eq!(c.trusted_pps, 0);
    assert_eq!(c.message_phase.samples, 0);
    assert_eq!(c.pps_period_ns(), period);
    assert!(!c.raw_pps_locked(80_600_000_000));
    assert_eq!(c.stratum(80_600_000_000), 16);
}

#[test]
fn uart_calendar_correction_cannot_flip_the_led_between_edges() {
    let mut c = acquired();
    c.pulse(81_000_000_000);
    let before = Indicators::snapshot(&c, 81_100_000_000);
    assert!(before.on);
    assert!(c.fix(BASE + 82, 81_180_000_000, 81_185_000_000));
    let after = Indicators::snapshot(&c, 81_500_000_000);
    assert_eq!(before.on, after.on);
    assert_eq!(c.pps_epoch(), Some(BASE + 81));
    c.pulse(82_000_000_000);
    assert_eq!(c.pps_epoch(), Some(BASE + 83));
    assert!(Indicators::snapshot(&c, 82_100_000_000).on);
}

#[test]
fn accuracy_thresholds_use_microsecond_jitter_statistics() {
    use pico_time_core::servo::Servo;
    let mut s = Servo::new();
    assert!(!s.accuracy(true).active);
    for _ in 0..60 {
        s.update(1_000_000_000);
    }
    let a = s.accuracy(true);
    assert!(a.active);
    assert_eq!((a.rms_us, a.filter_shift), (0, 10));
    assert!(!s.accuracy(false).active);
    for _ in 0..30 {
        s.update(1_005_000_000);
    }
    let a = s.accuracy(true);
    assert!(!a.active);
    assert!(a.rms_us > 3000);
    assert_eq!(a.filter_shift, 7);
    s = Servo::new();
    for _ in 0..60 {
        s.update(995_000_000);
    }
    s.update(1_005_000_000);
    let a = s.accuracy(true);
    assert!(!a.active);
    assert!(a.rms_us < 3000);
    assert_eq!(a.filter_shift, 8); // peak gate, rather than RMS gate, rejects it
}
