use pico_time_core::message_phase::MessagePhase;
#[repr(C)]
#[derive(Default)]
struct Reference {
    avg: i32,
    variance: i64,
    samples: u32,
    window: i32,
    consecutive: u8,
}
extern "C" {
    fn phase_reference_reset();
    fn phase_reference_step(
        pps: u64,
        message: u64,
        accuracy: bool,
        rms: u32,
        out: *mut Reference,
    ) -> bool;
}
#[test]
fn actual_c_phase_bootstrap_learning_outliers_reset_and_rounding_match() {
    // C oracle globals require all sequences in the same test.
    let mut seed = 56789u64;
    for initial in [-200_000i64, 0, 20_000, 180_000, 249_000, 251_000] {
        let mut rust = MessagePhase::new();
        unsafe { phase_reference_reset() };
        for i in 0..5000u64 {
            if i % 997 == 0 {
                rust.reset();
                unsafe { phase_reference_reset() };
            }
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let noise = ((seed >> 32) % 2001) as i64 - 1000;
            let spike = if i % 83 == 0 { 90_000 } else { 0 };
            let pps = (i + 1) * 1_000_000_000 + 321;
            let message = (pps as i64 + (initial + noise + spike) * 1000 + 777) as u64;
            let accuracy = i % 100 > 32;
            let rms = (seed % 4000) as u32;
            let mut c = Reference::default();
            let expected = unsafe { phase_reference_step(pps, message, accuracy, rms, &mut c) };
            assert_eq!(
                rust.observe(pps, message, accuracy, rms),
                expected,
                "sample {i}"
            );
            assert_eq!(
                (
                    rust.average_us,
                    rust.variance_us2,
                    rust.samples,
                    rust.window_us,
                    rust.consecutive
                ),
                (c.avg, c.variance, c.samples, c.window, c.consecutive)
            );
        }
    }
}
#[test]
fn learned_delay_is_not_an_absolute_50ms_limit_and_loss_restarts_bootstrap() {
    let mut p = MessagePhase::new();
    for i in 1..=50 {
        assert!(p.observe(i * 1_000_000_000, i * 1_000_000_000 + 180_000_000, true, 0));
    }
    assert_eq!((p.average_us, p.window_us), (180_000, 20_000));
    assert!(!p.observe(51_000_000_000, 51_700_000_000, true, 0));
    assert_eq!(p.consecutive, 0);
    assert_eq!(p.average_us, 180_000);
    assert!(!p.observe(52_000_000_000, 52_050_000_000, true, 0));
    p.reset();
    assert!(p.observe(53_000_000_000, 53_050_000_000, false, 0));
    assert_eq!(p.average_us, 50_000);
}
