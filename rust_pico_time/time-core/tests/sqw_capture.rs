use pico_time_core::sqw_capture::{
    Edge, Fault, Ingress, EDGE_MASK, FALL, GROUP, MAX_AGE_NS, RISE, SHIFT,
};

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
fn register_mask_does_not_consume_pps_gpio16_or_other_pins() {
    assert_eq!((GROUP, SHIFT), (2, 4));
    assert_eq!(EDGE_MASK, 0xc0);
    let every_pin = 0xffff_ffff;
    assert_eq!((every_pin & !EDGE_MASK) & 0xf, 0xf);
    let other = 0xffff_ff0f;
    assert_eq!(other & EDGE_MASK, 0);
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
