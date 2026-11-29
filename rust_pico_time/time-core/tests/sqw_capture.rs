use pico_time_core::sqw_capture::{Edge, EdgeRegister, Fault, Ingress, FALL, MAX_AGE_NS, RISE};

#[test]
fn task_delay_does_not_change_irq_time_or_edge_polarity() {
    let mut input = Ingress::new();
    input.capture(1_000_000_000, RISE);
    assert_eq!(
        input.take(1_020_000_000),
        Ok(Some(Edge {
            at_ns: 1_000_000_000,
            high: true
        }))
    );
    input.capture(1_500_000_000, FALL);
    assert_eq!(
        input.take(1_520_000_000),
        Ok(Some(Edge {
            at_ns: 1_500_000_000,
            high: false
        }))
    );
    assert_eq!(input.statistics.maximum_lag_ns, 20_000_000);
    assert_eq!(input.statistics.edges, 2);
    assert_eq!(input.take(1_520_000_000), Ok(None));
}

#[test]
fn ambiguous_edge_latches_purge_and_do_not_guess_from_current_pin_level() {
    let mut input = Ingress::new();
    input.capture(100, RISE);
    input.capture(200, FALL | RISE);
    input.capture(300, FALL);
    assert_eq!(input.take(400), Err(Fault::Ambiguous));
    assert_eq!(input.take(400), Ok(None));
    input.capture(500, RISE);
    assert_eq!(input.take(600).unwrap().unwrap().at_ns, 500);
    assert_eq!(input.statistics.ambiguous, 1);
}

#[test]
fn overflow_invalidates_all_pre_gap_edges_then_allows_fresh_capture() {
    let mut input = Ingress::new();
    for i in 0..9 {
        input.capture(i, RISE);
    }
    assert_eq!(input.take(20), Err(Fault::Overflow));
    assert_eq!(input.take(20), Ok(None));
    assert_eq!(input.statistics.overflows, 1);
    input.capture(21, FALL);
    assert!(!input.take(22).unwrap().unwrap().high);
}

#[test]
fn future_and_expired_edges_never_enter_clock_mapping() {
    for (at, now) in [(1, MAX_AGE_NS + 2), (100, 99)] {
        let mut input = Ingress::new();
        input.capture(at, RISE);
        assert_eq!(input.take(now), Err(Fault::Stale));
        assert_eq!(input.statistics.stale, 1);
        assert_eq!(input.take(now), Ok(None));
    }
    let mut input = Ingress::new();
    input.capture(1, RISE);
    assert!(input.take(MAX_AGE_NS + 1).unwrap().is_some());
}

#[test]
fn register_mask_acknowledges_only_selected_sqw_edges() {
    for (gpio, group, shift, mask) in [
        (6, 0, 24, 0x0c00_0000),
        (8, 1, 0, 0x0000_000c),
        (17, 2, 4, 0x0000_00c0),
        (27, 3, 12, 0x0000_c000),
    ] {
        let register = EdgeRegister::for_pin(gpio);
        assert_eq!(
            (register.group, register.shift, register.mask),
            (group, shift, mask)
        );
        assert_eq!((u32::MAX & !register.mask) >> register.shift & 0xf, 0b0011);
        assert_eq!(
            (register.mask & (0b1100 << register.shift)) >> register.shift,
            FALL | RISE
        );
    }
}

#[test]
fn captured_time_keeps_rtc_qualified_under_variable_task_dispatch_delay() {
    use pico_time_core::clock::Clock;
    let mut clock = Clock::new();
    let mut input = Ingress::new();
    for second in 1..=240u64 {
        let pps = second * 1_000_000_000;
        clock.pulse(pps);
        assert!(clock.fix(
            1_790_000_000 + second as i64,
            pps + 50_000_000,
            pps + 55_000_000
        ));
        for (offset, polarity) in [(300_000_000, RISE), (800_000_000, FALL)] {
            input.capture(pps + offset, polarity);
            let delay = (second % 3) * 20_000_000;
            let edge = input.take(pps + offset + delay).unwrap().unwrap();
            clock.rtc_edge_level(edge.at_ns, edge.high);
        }
        if second > 100 {
            assert!(clock.rtc_qualified(pps + 850_000_000));
        }
    }
    assert_eq!(clock.rtc_phase.offset_ns, 300_000_000);
    assert_eq!(input.statistics.maximum_lag_ns, 40_000_000);
}
