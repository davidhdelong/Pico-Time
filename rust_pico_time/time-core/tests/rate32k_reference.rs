use pico_time_core::rtc::Rate32k;
unsafe extern "C" {
    fn rtc_32k_observe(f: *mut Rate32k, t: u64, sequence: u32, locked: bool, pps_period: u32);
}

#[test]
fn c_32k_qualification_gap_outlier_and_gnss_loss_policy_match() {
    let (mut r, mut c) = (Rate32k::default(), Rate32k::default());
    let mut t = 1_000_000_000;
    let mut seq = u32::MAX - 200;
    for i in 0..1800 {
        let locked = !(400..600).contains(&i);
        t += if i == 800 {
            2_000_000_000
        } else {
            1_000_000_000
        };
        seq = seq.wrapping_add(if i == 900 { 3 } else { 1 });
        // A rate discontinuity invalidates its filter; clean blocks recover.
        let period = if (1000..1300).contains(&i) {
            1_000_020_000
        } else {
            1_000_000_000
        };
        r.observe(t, seq, locked, period);
        unsafe {
            rtc_32k_observe(&mut c, t, seq, locked, period);
        }
        assert_eq!(
            (
                r.enabled,
                r.valid,
                r.last_ns,
                r.base_ns,
                r.sequence,
                r.base_sequence,
                r.samples,
                r.rejects,
                r.good_blocks,
                r.last_reject
            ),
            (
                c.enabled,
                c.valid,
                c.last_ns,
                c.base_ns,
                c.sequence,
                c.base_sequence,
                c.samples,
                c.rejects,
                c.good_blocks,
                c.last_reject
            )
        );
        assert_eq!(r.frequency_error_ppm, c.frequency_error_ppm);
        assert_eq!(r.uncertainty_ppm, c.uncertainty_ppm);
        assert_eq!(r.pico_period_ns, c.pico_period_ns);
    }
}
