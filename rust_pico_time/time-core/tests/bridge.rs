// Exercise the actual cross-core handoff without hardware drivers.
#[path = "../../firmware/src/bridge.rs"]
mod bridge;
#[path = "../../firmware/src/mailbox.rs"]
mod mailbox;
#[allow(dead_code)]
#[path = "../../firmware/src/status.rs"]
mod status;
use pico_time_core::{
    indicators::{Indicators, Mode},
    ntp, NS,
};

fn frame() -> status::State {
    let mut s = status::State::new();
    for n in 1..=120u64 {
        let p = n * NS as u64;
        s.clock.pulse(p);
        assert!(s
            .clock
            .fix(1_790_000_000 + n as i64, p + 20_000_000, p + 100_000_000));
        s.clock.rtc_edge(p + 300_000_000);
    }
    s.rtc_aging = -8;
    s.display_updates = 42;
    s
}

#[test]
fn publish_precedes_led_wake_and_preserves_physical_pps_epoch() {
    let mut frames = mailbox::Mailbox::new();
    let mut reports = mailbox::Mailbox::new();
    let (mut tx, rx) = frames.split();
    let (report_tx, _) = reports.split();
    let mut net = bridge::Network::new(rx, report_tx);
    let mut s = frame();
    let edge = 121 * NS as u64;
    s.clock.pulse(edge);
    assert!(bridge::publish_frame(&mut tx, s, edge + 1000, || {
        let received = net.snapshot();
        assert_eq!(received.snapshot_published_ns, edge + 1000);
        let indicator = Indicators::snapshot(&received.clock, edge + 2000);
        assert_eq!(indicator.mode, Mode::Pps);
        assert_eq!(indicator.utc_seconds, Some(1_790_000_121));
        assert!(indicator.on);
        assert_ne!(indicator.digits(0)[1] & 0x80, 0);
    }));
}

#[test]
fn counter_reports_cannot_replace_timing_and_snapshots_are_owned_copies() {
    let mut frames = mailbox::Mailbox::new();
    let mut reports = mailbox::Mailbox::new();
    let (mut tx, rx) = frames.split();
    let (report_tx, mut report_rx) = reports.split();
    let mut net = bridge::Network::new(rx, report_tx);
    let mut producer = frame();
    assert!(tx.try_publish(producer));
    net.update(|c| {
        c.http_requests = 100;
        c.led_on = true;
    });
    let mut snapshot = net.snapshot();
    assert_eq!(snapshot.http_requests, 100);
    snapshot.clock.capture_fault();
    snapshot.rtc_aging = 127;
    assert_eq!(snapshot.rtc_aging, 127);
    let cached = net.snapshot();
    assert!(cached.clock.gps_locked(120_500_000_000));
    assert_eq!(cached.rtc_aging, -8);
    report_rx.try_read().unwrap().apply(&mut producer);
    assert_eq!(producer.http_requests, 100);
    assert_eq!(producer.display_updates, 42);
    assert_eq!(producer.rtc_aging, -8);
    assert!(producer.clock.gps_locked(120_500_000_000));
    // A new producer frame contains delayed network counters. Local counters win.
    assert!(tx.try_publish(producer));
    net.update(|c| c.http_requests += 1);
    assert_eq!(net.snapshot().http_requests, 101);
}

#[test]
fn stopped_producer_cannot_keep_cached_time_or_led_in_gps_lock() {
    let mut frames = mailbox::Mailbox::new();
    let mut reports = mailbox::Mailbox::new();
    let (mut tx, rx) = frames.split();
    let (report_tx, _) = reports.split();
    let mut net = bridge::Network::new(rx, report_tx);
    assert!(tx.try_publish(frame()));
    let clock = net.snapshot().clock;
    assert!(clock.gps_locked(120_500_000_000));
    assert!(!clock.gps_locked(133_000_000_000));
    assert_eq!(
        Indicators::snapshot(&clock, 133_000_000_000).mode,
        Mode::Off
    );
    let mut request = [0u8; 48];
    request[0] = 0x23;
    let fresh = ntp::reply(&request, &clock, 120_500_000_000, 120_500_001_000).unwrap();
    assert_eq!(fresh[1], 1);
    assert_eq!(&fresh[12..16], b"GPS ");
    let stale = ntp::reply(&request, &clock, 133_000_000_000, 133_000_001_000).unwrap();
    assert_ne!(stale[1], 1);
    assert_ne!(&stale[12..16], b"GPS ");
}

#[test]
fn watchdog_requires_a_heartbeat_even_without_wifi_association() {
    use bridge::network_heartbeat_fresh;
    const S: u64 = 1_000_000_000;
    assert!(network_heartbeat_fresh(29 * S, 0, 0));
    assert!(!network_heartbeat_fresh(30 * S, 0, 0));
    assert!(network_heartbeat_fresh(31 * S, 0, 30 * S));
    assert!(!network_heartbeat_fresh(35 * S, 0, 30 * S));
}
