use pico_time_core::{
    edge_observer::RisingEdgeObserver,
    uncertainty::{placement, EdgeBracket},
};

#[test]
fn rise_during_timeout_or_loop_restart_keeps_the_last_low_observation() {
    // Sweep the physical rise across a 50 us timer wakeup and level-check
    // window. The high read must publish evidence even after a timeout.
    for edge in 1_000_000..=1_052_000 {
        let mut observer = RisingEdgeObserver::default();
        let mut bracket = None;
        for before in [990_000, 1_000_000, 1_051_000, 1_053_000, 1_054_000] {
            let read = before + 500;
            if let Some(b) = observer.observe(before, before + 1000, read >= edge) {
                assert!(bracket.replace(b).is_none(), "duplicate rising edge");
            }
        }
        let b = bracket.expect("rising edge lost at timeout/loop boundary");
        assert!(b.low_ns <= edge && edge <= b.high_ns);
        assert!(placement(edge, &[b, EdgeBracket::default()]).valid);
    }
}

#[test]
fn startup_high_and_repeated_high_do_not_invent_edges() {
    let mut observer = RisingEdgeObserver::default();
    assert!(observer.observe(10_000, 11_000, true).is_none());
    assert!(observer.observe(20_000, 21_000, false).is_none());
    assert!(observer.observe(30_000, 31_000, true).is_some());
    assert!(observer.observe(40_000, 41_000, true).is_none());
    assert!(observer.observe(50_000, 51_000, false).is_none());
    assert!(observer.observe(60_000, 61_000, true).is_some());
}

#[test]
fn timeout_polling_uses_the_latest_confirmed_low() {
    let mut observer = RisingEdgeObserver::default();
    for t in (10_000..1_000_000).step_by(50_000) {
        assert!(observer.observe(t, t + 1000, false).is_none());
    }
    let b = observer.observe(1_000_000, 1_001_000, true).unwrap();
    assert_eq!(b.low_ns, 959_000);
    assert_eq!(b.high_ns, 1_002_000);
}

#[test]
fn long_scheduler_gap_cannot_become_valid_precision_evidence() {
    let mut observer = RisingEdgeObserver::default();
    observer.observe(1_000_000, 1_001_000, false);
    let b = observer.observe(601_000_000, 601_001_000, true).unwrap();
    assert!(!placement(2_000_000, &[b, EdgeBracket::default()]).valid);
}

#[test]
fn invalid_timestamp_order_discards_low_evidence() {
    let mut observer = RisingEdgeObserver::default();
    observer.observe(10_000, 11_000, false);
    assert!(observer.observe(20_000, 19_000, true).is_none());
    assert!(observer.observe(30_000, 31_000, true).is_none());
}
