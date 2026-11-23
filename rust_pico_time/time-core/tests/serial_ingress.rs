use pico_time_core::{clock::Clock, gnss, serial::Ingress};
use std::collections::VecDeque;

#[test]
fn checksum_diagnostics_distinguish_invalid_content_and_survive_parser_reset() {
    let body = "GPRMC,999999.00,A,,,,,0,0,201126,,,A";
    let sum = body.bytes().fold(0, |a, b| a ^ b);
    let sentence = format!("{}{}*{:02X}\r", '$', body, sum);
    assert!(gnss::checksum_valid(sentence.as_bytes()));
    assert!(gnss::rmc(sentence.as_bytes()).is_none());
    let mut corrupt = sentence.into_bytes();
    corrupt[3] ^= 1;
    assert!(!gnss::checksum_valid(&corrupt));
    let mut parser = gnss::Ubx::new();
    for byte in [0xb5, 0x62, 0x01, 0xff, 0, 0, 0, 0] {
        assert!(parser.feed_event(byte).is_none());
    }
    assert_eq!(parser.checksum_errors(), 1);
    parser.reset();
    assert_eq!(parser.checksum_errors(), 1);
}

#[test]
fn configuring_uart_discards_noise_before_start_and_never_resets_live_errors() {
    let mut input = Ingress::configuring();
    for (i, word) in [0x100 | b'X' as u16, 0x800 | b'Y' as u16, b'$' as u16]
        .into_iter()
        .enumerate()
    {
        assert!(input.word(word, i as u64 * 1000).is_none());
    }
    assert!(!input.statistics.receiving);
    assert_eq!(input.statistics.hardware_errors, 0);
    assert_eq!(input.statistics.startup_discarded_bytes, 3);
    assert_eq!(input.statistics.startup_error_flags, 9);
    assert!(input.start_receive(600_000_000));
    assert_eq!(input.statistics.receive_started_ns, 600_000_000);
    let first = input.word(b'$' as u16, 600_001_000).unwrap();
    assert_eq!(first.at_ns, 600_001_000);
    assert_eq!(first.generation, 1);
    assert!(input.word(0x100 | b'X' as u16, 600_002_000).is_none());
    assert_eq!(input.statistics.hardware_errors, 1);
    assert!(input.dropping);
    assert!(!input.start_receive(700_000_000));
    assert_eq!(input.statistics.hardware_errors, 1);
    assert_eq!(input.statistics.receive_started_ns, 600_000_000);
    assert_eq!(input.statistics.startup_error_flags, 9);
}

#[test]
fn consuming_a_queued_byte_never_replaces_its_irq_timestamp() {
    let mut input = Ingress::new();
    let byte = input.word(b'$' as u16, 1_000_000).unwrap();
    input.consumed(byte, 1_001_000_000);
    assert_eq!(byte.at_ns, 1_000_000);
    assert_eq!(input.statistics.last_lag_ns, 1_000_000_000);
    assert_eq!(input.statistics.maximum_lag_ns, 1_000_000_000);
    let next = input.word(b'G' as u16, 1_002_000_000).unwrap();
    input.consumed(next, 1_002_010_000);
    assert_eq!(input.statistics.last_lag_ns, 10_000);
    assert_eq!(input.statistics.maximum_lag_ns, 1_000_000_000);
}

#[test]
fn every_pl011_receive_error_discards_the_partial_stream_until_purge() {
    for error in [0x100, 0x200, 0x400, 0x800, 0xf00] {
        let mut input = Ingress::new();
        assert!(input.word(error | b'A' as u16, 1000).is_none());
        assert!(input.dropping);
        assert!(input.word(b'$' as u16, 2000).is_none());
        input.hardware_error();
        assert_eq!(input.statistics.generation, 1);
        assert_eq!(input.statistics.hardware_errors, 2);
        input.recovered(); // caller has purged queued bytes
        let byte = input.word(b'$' as u16, 3000).unwrap();
        assert_eq!(byte.generation, 1);
        assert_eq!(input.statistics.bytes, 3);
    }
}

#[test]
fn overflow_is_one_gap_and_no_pre_gap_bytes_survive_recovery() {
    let mut input = Ingress::new();
    let mut queue = VecDeque::new();
    for i in 0..100 {
        if let Some(byte) = input.word(b'X' as u16, i * 1000) {
            if queue.len() == 4 {
                input.overflow();
            } else {
                queue.push_back(byte);
            }
        }
    }
    assert!(input.dropping);
    assert_eq!(input.statistics.queue_overflows, 1);
    assert_eq!(input.statistics.bytes, 100);
    assert_eq!(queue.len(), 4);
    queue.clear();
    input.recovered();
    queue.push_back(input.word(b'$' as u16, 101_000).unwrap());
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].byte, b'$');
    assert_eq!(queue[0].generation, 1);
}

fn acquired() -> Clock {
    let mut c = Clock::new();
    for n in 1..=120 {
        let p = n * 1_000_000_000;
        c.pulse(p);
        assert!(c.fix(1_790_000_000 + n as i64, p + 180_000_000, p + 185_000_000));
        c.rtc_edge(p + 300_000_000);
    }
    c
}
#[test]
fn a_whole_second_old_queued_message_cannot_relabel_current_pps() {
    let mut c = acquired();
    c.pulse(121_000_000_000);
    c.pulse(122_000_000_000);
    let mut input = Ingress::new();
    let body = "GPRMC,123456.00,A,,,,,0,0,201126,,,A";
    let sum = body.bytes().fold(0, |a, b| a ^ b);
    let sentence = format!("${body}*{sum:02X}\r");
    let bytes: Vec<_> = sentence
        .bytes()
        .enumerate()
        .map(|(i, b)| {
            input
                .word(b as u16, 121_180_000_000 + i as u64 * 87_000)
                .unwrap()
        })
        .collect();
    let first = bytes[0].at_ns;
    let text: Vec<_> = bytes
        .into_iter()
        .map(|b| {
            input.consumed(b, 122_200_000_000);
            b.byte
        })
        .collect();
    let fix = gnss::rmc(&text).unwrap();
    let last_update = c.last_utc_message_ns;
    assert!(!c.fix(fix.epoch, first, 122_200_000_000));
    assert_eq!(c.pps_epoch(), Some(1_790_000_122));
    assert_eq!(c.last_utc_message_ns, last_update);
    assert!(input.statistics.maximum_lag_ns >= 1_000_000_000);
}

#[test]
fn uart_fault_keeps_physical_rate_and_rtc_while_requalifying_utc() {
    let mut c = acquired();
    let period = c.pps_period_ns();
    let reference = c.trusted_pps;
    assert!(c.rtc_qualified(120_500_000_000));
    c.message_fault();
    assert_eq!(c.pps_period_ns(), period);
    assert_eq!(c.trusted_pps, reference);
    assert!(c.rtc_qualified(120_500_000_000));
    assert_eq!(c.message_phase.samples, 0);
    assert_eq!(c.pps_timing_ticks, 0);
    assert!(!c.raw_pps_locked(120_500_000_000));
    for n in 121..=140 {
        let p = n * 1_000_000_000;
        c.pulse(p);
        assert!(c.fix(1_790_000_000 + n as i64, p + 50_000_000, p + 55_000_000));
        c.rtc_edge(p + 300_000_000);
    }
    assert_eq!(c.stratum(140_500_000_000), 1);
    assert_eq!(c.message_phase.average_us, 50_000);
}
