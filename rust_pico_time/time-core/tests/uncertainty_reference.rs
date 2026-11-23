use pico_time_core::{
    timing::Quality,
    uncertainty::{self, EdgeBracket, Placement, Uncertainty},
};
unsafe extern "C" {
    fn ntp_placement_details(time: u64, brackets: *const EdgeBracket) -> Placement;
    fn ntp_dispersion_from_ns(ns: u64) -> u32;
    fn ntp_dispersion_to_ns(raw: u32) -> u64;
    fn ntp_pps_uncertainty(
        age: u64,
        capture: u64,
        rms: u64,
        mad: u64,
        innovation: i64,
        samples: u32,
        slew: i64,
    ) -> Uncertainty;
    fn ntp_coarse_uncertainty(age: u64, valid: bool, slew: i64) -> Uncertainty;
    fn ntp_response_header(
        packet: *mut u8,
        rx: Quality,
        tx: Quality,
        rx_valid: bool,
        tx_valid: bool,
        leap: u8,
        rx_uncertainty: u64,
        tx_uncertainty: u64,
    );
}
fn compare(a: Uncertainty, b: Uncertainty) {
    assert_eq!(
        (
            a.age_ns,
            a.capture_ns,
            a.phase_ns,
            a.growth_ns,
            a.margin_ns,
            a.slew_ns,
            a.total_ns
        ),
        (
            b.age_ns,
            b.capture_ns,
            b.phase_ns,
            b.growth_ns,
            b.margin_ns,
            b.slew_ns,
            b.total_ns
        )
    );
    assert_eq!(a.frequency_uncertainty_ppm, b.frequency_uncertainty_ppm);
}

#[test]
fn c_ntp_dispersion_matches_with_upward_rounding_and_saturation() {
    for ns in [
        0,
        1,
        15000,
        15258,
        15259,
        100000,
        999999999,
        1000000000,
        65_535_999_999_999,
        65_536_000_000_000,
        u64::MAX,
    ] {
        let raw = uncertainty::dispersion_from_ns(ns);
        assert_eq!(raw, unsafe { ntp_dispersion_from_ns(ns) });
        assert_eq!(uncertainty::dispersion_to_ns(raw), unsafe {
            ntp_dispersion_to_ns(raw)
        });
        if raw != u32::MAX {
            assert!(uncertainty::dispersion_to_ns(raw) >= ns);
        }
    }
}

#[test]
fn c_pps_and_coarse_error_budgets_match_all_envelopes() {
    for age in [0, 1000, 100_000_000, 1_500_000_000, u64::MAX] {
        for (rms, mad, innovation, samples) in [
            (0, 0, 0, 0),
            (100, 1000, -500, 59),
            (10000, 0, 0, 60),
            (100, 1000000, -10000, 100),
            (u64::MAX, 1000, i64::MIN, 0),
        ] {
            for slew in [0, -500000, i64::MIN] {
                compare(
                    uncertainty::pps(age, 100000, rms, mad, innovation, samples, slew),
                    unsafe {
                        ntp_pps_uncertainty(age, 100000, rms, mad, innovation, samples, slew)
                    },
                );
                for valid in [false, true] {
                    compare(uncertainty::coarse(age, valid, slew), unsafe {
                        ntp_coarse_uncertainty(age, valid, slew)
                    });
                }
            }
        }
    }
}

#[test]
fn c_physical_edge_bounds_match_including_high_counters_and_missing_edges() {
    for base in [
        1_000_000_000u64,
        i64::MAX as u64 + 1,
        u64::MAX - 4_000_000_000,
    ] {
        let brackets = [
            EdgeBracket {
                low_ns: base + 99999000,
                high_ns: base + 100010000,
            },
            EdgeBracket {
                low_ns: base + 1099999000,
                high_ns: base + 1100010000,
            },
        ];
        for delta in [0, 100000000, 1100000000, 2000000000] {
            let time = base + delta;
            let r = uncertainty::placement(time, &brackets);
            let c = unsafe { ntp_placement_details(time, brackets.as_ptr()) };
            assert_eq!(
                (r.bound_ns, r.window_ns, r.offset_ns, r.valid),
                (c.bound_ns, c.window_ns, c.offset_ns, c.valid)
            );
        }
    }
    let missing = [EdgeBracket::default(); 2];
    assert!(!uncertainty::placement(1_000_000_000, &missing).valid);
}

#[test]
fn c_ntp_header_matches_source_changes_validity_and_error_bounds() {
    for rx in [
        Quality::None,
        Quality::Pps,
        Quality::RtcSqw,
        Quality::CoarseGps,
        Quality::CoarseRtc,
    ] {
        for tx in [
            Quality::None,
            Quality::Pps,
            Quality::RtcSqw,
            Quality::CoarseGps,
            Quality::CoarseRtc,
        ] {
            for valid in [false, true] {
                for error in [0, 100000, 4000000000, u64::MAX] {
                    let mut r = [0xa5; 48];
                    let mut c = r;
                    uncertainty::response_header(&mut r, rx, tx, valid, true, error, 200000);
                    unsafe {
                        ntp_response_header(c.as_mut_ptr(), rx, tx, valid, true, 0, error, 200000);
                    }
                    assert_eq!(r, c);
                }
            }
        }
    }
}
