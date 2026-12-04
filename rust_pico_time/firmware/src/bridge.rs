//! Immutable timing snapshots to core 1, network-owned counters back to core 0.
use crate::{
    mailbox::{Publisher, Subscriber},
    status::State,
};

#[derive(Clone, Copy)]
pub struct Counters {
    pub ntp_requests: u64,
    pub ntp_responses: u64,
    pub ntp_errors: u64,
    pub ntp_limited: u64,
    pub ntp_malformed: u64,
    pub http_failures: pico_time_core::http_request::HttpFailures,
    pub http_requests: u64,
    pub ip_address: [u8; 4],
    pub wifi_link: bool,
    pub last_network_poll: u64,
    pub wifi_joins: u64,
    pub wifi_join_attempts: u64,
    pub wifi_join_failures: u64,
    pub wifi_join_timeouts: u64,
    pub led_updates: u64,
    pub led_on: bool,
    pub led_pps_latency_us: u64,
    pub broadcast: pico_time_core::broadcast::Counters,
    pub wifi_rssi: i32,
    pub wifi_rssi_updated_ns: u64,
}
impl Counters {
    pub const fn new() -> Self {
        Self {
            ntp_requests: 0,
            ntp_responses: 0,
            ntp_errors: 0,
            ntp_limited: 0,
            ntp_malformed: 0,
            http_failures: pico_time_core::http_request::HttpFailures::ZERO,
            http_requests: 0,
            ip_address: [0; 4],
            wifi_link: false,
            last_network_poll: 0,
            wifi_joins: 0,
            wifi_join_attempts: 0,
            wifi_join_failures: 0,
            wifi_join_timeouts: 0,
            led_updates: 0,
            led_on: false,
            led_pps_latency_us: 0,
            broadcast: pico_time_core::broadcast::Counters::new(),
            wifi_rssi: -127,
            wifi_rssi_updated_ns: 0,
        }
    }
    pub fn apply(self, s: &mut State) {
        s.ntp_requests = self.ntp_requests;
        s.ntp_responses = self.ntp_responses;
        s.ntp_errors = self.ntp_errors;
        s.ntp_limited = self.ntp_limited;
        s.ntp_malformed = self.ntp_malformed;
        s.http_failures = self.http_failures;
        s.http_requests = self.http_requests;
        s.ip_address = self.ip_address;
        s.wifi_link = self.wifi_link;
        s.last_network_poll = self.last_network_poll;
        s.wifi_joins = self.wifi_joins;
        s.wifi_join_attempts = self.wifi_join_attempts;
        s.wifi_join_failures = self.wifi_join_failures;
        s.wifi_join_timeouts = self.wifi_join_timeouts;
        s.led_updates = self.led_updates;
        s.led_on = self.led_on;
        s.led_pps_latency_us = self.led_pps_latency_us;
        s.broadcast = self.broadcast;
        s.wifi_rssi = self.wifi_rssi;
        s.wifi_rssi_updated_ns = self.wifi_rssi_updated_ns;
    }
}

/// Wi-Fi association and DHCP do not determine core-1 executor liveness.
pub fn network_heartbeat_fresh(now: u64, startup_ns: u64, heartbeat_ns: u64) -> bool {
    if heartbeat_ns == 0 {
        now.saturating_sub(startup_ns) < 30_000_000_000
    } else {
        now.saturating_sub(heartbeat_ns) < 5_000_000_000
    }
}

pub struct Network<'a> {
    frames: Subscriber<'a, State>,
    reports: Publisher<'a, Counters>,
    cached: State,
    counters: Counters,
}
impl<'a> Network<'a> {
    pub fn new(frames: Subscriber<'a, State>, reports: Publisher<'a, Counters>) -> Self {
        Self {
            frames,
            reports,
            cached: State::new(),
            counters: Counters::new(),
        }
    }
    pub fn snapshot(&mut self) -> State {
        if let Some(frame) = self.frames.try_read() {
            self.cached = frame;
        }
        let mut snapshot = self.cached;
        self.counters.apply(&mut snapshot);
        snapshot
    }
    pub fn update(&mut self, f: impl FnOnce(&mut Counters)) {
        f(&mut self.counters);
        let _ = self.reports.try_publish(self.counters);
    }
}

/// Publish before waking the radio LED task: it must see the new PPS epoch.
pub fn publish_frame(
    publisher: &mut Publisher<'_, State>,
    mut frame: State,
    now: u64,
    wake: impl FnOnce(),
) -> bool {
    frame.snapshot_published_ns = now;
    if publisher.try_publish(frame) {
        wake();
        true
    } else {
        false
    }
}
