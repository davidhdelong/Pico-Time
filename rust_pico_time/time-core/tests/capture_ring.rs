use pico_time_core::capture_ring::{Consumer, FaultKind, Status};
#[path = "../../firmware/src/pps_dma_config.rs"]
mod config;
#[path = "../../firmware/src/pps_dma_ring.rs"]
mod memory;
#[allow(dead_code)]
#[path = "../../firmware/src/status.rs"]
mod status;
unsafe extern "C" {
    fn capture_ring_reference(producer: u32, consumer: u32, next: *mut u32, slot: *mut u32) -> u32;
}
const BASE: u32 = 0x2000_0000;
#[test]
fn startup_bracket_requires_order_and_bounded_width_without_overflow() {
    use pico_time_core::capture_ring::start_anchor;
    assert_eq!(start_anchor(1000, 2000), Some(1500));
    assert_eq!(start_anchor(1000, 11000), Some(6000));
    assert_eq!(start_anchor(1000, 11001), None);
    assert_eq!(start_anchor(2000, 1000), None);
    assert_eq!(
        start_anchor(u64::MAX - 1000, u64::MAX),
        Some(u64::MAX - 500)
    );
}
fn status(producer: u8) -> Status {
    Status {
        write_address: BASE + 4 * producer as u32,
        busy: true,
        bus_error: false,
        fifo_stalled: false,
    }
}

#[test]
fn ring_decisions_match_actual_c_for_every_producer_consumer_pair() {
    for consumed in 0..16u8 {
        for producer in 0..16u8 {
            let mut reader = Consumer::default();
            for i in 0..consumed {
                assert_eq!(
                    reader
                        .inspect(i as u64 * 1000, BASE, status(i + 1))
                        .unwrap(),
                    Some(i)
                );
                reader
                    .commit(i as u64 * 1000, BASE, status(i + 1).write_address)
                    .unwrap();
            }
            let mut next = 0;
            let mut slot = 0;
            let c = unsafe {
                capture_ring_reference(producer as u32, consumed as u32, &mut next, &mut slot)
            };
            let r = reader.inspect(100_000, BASE, status(producer));
            match c {
                0 => assert_eq!(r.unwrap(), None),
                1 => {
                    assert_eq!(r.unwrap(), Some(slot as u8));
                    reader
                        .commit(100_000, BASE, status(producer).write_address)
                        .unwrap();
                    assert_eq!(next, producer as u32);
                    assert_eq!(
                        reader.inspect(101_000, BASE, status(producer)).unwrap(),
                        None
                    );
                }
                2 => {
                    let fault = r.unwrap_err();
                    assert_eq!(fault.kind, FaultKind::Backlog);
                    assert!(fault.backlog);
                }
                _ => panic!("bad C reference result"),
            }
        }
    }
}

#[test]
fn ring_allocation_and_actual_register_plan_match_rp2350_dma_contract() {
    let ring = memory::Ring::new();
    assert_eq!(core::mem::align_of::<memory::Ring>(), 64);
    assert_eq!(core::mem::size_of::<memory::Ring>(), 64);
    assert!((ring.address() as usize).is_multiple_of(64));
    assert_eq!(ring.read_word(16), None);
    let control = config::control(1, rp_pac::dma::vals::TreqSel::PIO1_RX0);
    assert!(control.en() && control.incr_write() && control.ring_sel() && control.irq_quiet());
    assert!(!control.incr_read() && !control.bswap());
    assert_eq!(control.ring_size(), 6);
    assert_eq!(control.chain_to(), 1);
    assert_eq!(control.data_size(), rp_pac::dma::vals::DataSize::SIZE_WORD);
    assert_eq!(control.treq_sel(), rp_pac::dma::vals::TreqSel::PIO1_RX0);
    assert_eq!(config::count().0, u32::MAX); // Pico SDK's encoded endless count.
    assert_eq!(
        config::count().mode(),
        rp_pac::dma::vals::TransCountMode::ENDLESS
    );
}

#[test]
fn repeated_memory_wrap_preserves_each_word_without_exposing_references() {
    let ring = memory::Ring::new();
    let base = ring.address() as u32;
    let mut reader = Consumer::default();
    for n in 0..10000u32 {
        let slot = (n & 15) as u8;
        let producer = ((n + 1) & 15) as u8;
        unsafe { core::ptr::write_volatile(ring.address().add(slot as usize), n) };
        let now = n as u64 * 1_000_000_000;
        let mut s = status(producer);
        s.write_address = base + 4 * producer as u32;
        let index = reader.inspect(now, base, s).unwrap().unwrap();
        assert_eq!(ring.read_word(index), Some(n));
        reader
            .commit(now, base, base + 4 * producer as u32)
            .unwrap();
    }
}

#[test]
fn full_wrap_during_a_service_gap_and_wrong_time_order_fail_closed() {
    let mut reader = Consumer::default();
    assert_eq!(
        reader.inspect(1_000_000_000, BASE, status(0)).unwrap(),
        None
    );
    assert_eq!(
        reader
            .inspect(17_000_000_000, BASE, status(0))
            .unwrap_err()
            .kind,
        FaultKind::ServiceGap
    );
    assert_eq!(
        reader
            .inspect(16_000_000_000, BASE, status(1))
            .unwrap_err()
            .kind,
        FaultKind::ServiceGap
    );
}

#[test]
fn stalls_bus_failures_stopped_dma_and_bad_addresses_reject_before_read() {
    for kind in [
        FaultKind::FifoStall,
        FaultKind::DmaBus,
        FaultKind::DmaStopped,
        FaultKind::Address,
    ] {
        let mut s = status(1);
        match kind {
            FaultKind::FifoStall => s.fifo_stalled = true,
            FaultKind::DmaBus => s.bus_error = true,
            FaultKind::DmaStopped => s.busy = false,
            FaultKind::Address => s.write_address = BASE + 1,
            _ => unreachable!(),
        }
        assert_eq!(
            Consumer::default().inspect(100, BASE, s).unwrap_err().kind,
            kind
        );
    }
    for addr in [BASE - 4, BASE + 64, BASE + 2] {
        let mut s = status(1);
        s.write_address = addr;
        assert_eq!(
            Consumer::default().inspect(100, BASE, s).unwrap_err().kind,
            FaultKind::Address
        );
    }
}

#[test]
fn producer_advance_or_late_commit_cannot_publish_the_read_word() {
    let mut reader = Consumer::default();
    assert_eq!(reader.inspect(100, BASE, status(1)).unwrap(), Some(0));
    assert!(
        reader
            .commit(200, BASE, status(2).write_address)
            .unwrap_err()
            .backlog
    );
    assert_eq!(
        reader
            .commit(200, BASE, status(1).write_address)
            .unwrap_err()
            .kind,
        FaultKind::Sequence
    );
    let mut reader = Consumer::default();
    reader.inspect(100, BASE, status(1)).unwrap();
    assert_eq!(
        reader
            .commit(1_500_000_101, BASE, status(1).write_address)
            .unwrap_err()
            .kind,
        FaultKind::ServiceGap
    );
}

#[test]
fn transport_backlog_clears_gps_precision_holds_rtc_and_requires_reacquisition() {
    use pico_time_core::{
        indicators::{Indicators, Mode},
        ntp,
        timing::Quality,
    };
    let mut s = status::State::new();
    s.clock.physical_bounds_required = true;
    let pulse = |s: &mut status::State, n: u64| {
        let edge = n * 1_000_000_000;
        s.clock.pulse(edge);
        s.clock
            .pps_bracket_at(edge - 5000, edge + 6000, edge + 5000);
        s.clock.fix(
            1_790_000_000 + n as i64,
            edge + 20_000_000,
            edge + 100_000_000,
        );
        s.clock.rtc_edge(edge + 300_000_000);
    };
    for n in 1..=120 {
        pulse(&mut s, n);
    }
    let now = 120_500_000_000;
    assert_eq!(s.clock.stratum(now), 1);
    assert!(s.clock.rtc_qualified(now));
    let fault = Consumer::default()
        .inspect(now, BASE, self::status(2))
        .unwrap_err();
    s.capture_fault(fault.kind.name(), fault.backlog);
    assert_eq!(s.pps_capture_faults, 1);
    assert_eq!(s.pps_dma_overruns, 1);
    assert_eq!(s.pps_capture_fault_reason, "DMA_BACKLOG");
    assert_eq!(s.clock.trusted_pps, 0);
    assert_eq!(s.clock.source_quality(now), Quality::RtcSqw);
    let indicator = Indicators::snapshot(&s.clock, now);
    assert_eq!(indicator.mode, Mode::Rtc);
    assert!(indicator.on && indicator.colon_on);
    let mut request = [0; 48];
    request[0] = 0x23;
    assert_eq!(
        ntp::reply(&request, &s.clock, now, now + 1000).unwrap()[1],
        2
    );
    pulse(&mut s, 121);
    assert_ne!(s.clock.source_quality(121_500_000_000), Quality::Pps);
    for n in 122..=140 {
        pulse(&mut s, n);
    }
    assert_eq!(s.clock.stratum(140_500_000_000), 1);
    assert_eq!(s.pps_dma_overruns, 1);
}
