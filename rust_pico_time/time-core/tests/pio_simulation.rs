//! Execute the actual firmware PIO instructions, fast forwarding steady loops.
use pico_time_core::clock::{pio_elapsed, pio_first};
#[path = "../../firmware/src/pps_program.rs"]
mod pps_program;

#[derive(Default)]
struct Machine {
    pc: usize,
    x: u32,
    isr: u32,
    cycle: u64,
    captured: u64,
    fifo: Vec<(u32, u64)>,
    stalled: bool,
    irq_count: u64,
}
impl Machine {
    fn step(&mut self, pin: bool, program: &pio::Program<32>) {
        let op = program.code[self.pc];
        let mut next = if self.pc == program.wrap.source as usize {
            program.wrap.target as usize
        } else {
            self.pc + 1
        };
        assert_eq!(op & 0x1f00, 0, "unexpected delay or sideset");
        if op >> 13 == 0 {
            let jump = match (op >> 5) & 7 {
                0 => true,
                2 => {
                    let result = self.x != 0;
                    self.x = self.x.wrapping_sub(1);
                    result
                }
                6 => pin,
                other => panic!("unsupported jump {other}"),
            };
            if jump {
                next = (op & 31) as usize;
            }
        } else {
            match op {
                0xa02b => self.x = u32::MAX,
                0xa0c1 => {
                    self.isr = self.x;
                    self.captured = self.cycle;
                }
                0x8020 => {
                    if self.fifo.len() == 4 {
                        self.stalled = true;
                        next = self.pc;
                    } else {
                        self.fifo.push((self.isr, self.captured));
                        self.isr = 0;
                    }
                }
                0xc001 => {
                    self.irq_count += 1;
                } // Non-blocking IRQ, one cycle as in C.
                other => panic!("unsupported opcode {other:#x}"),
            }
        }
        self.pc = next;
        self.cycle += 1;
    }

    fn advance(
        &mut self,
        until: u64,
        period: u64,
        rise: u64,
        width: u64,
        consume: bool,
    ) -> Vec<(u32, u64)> {
        let program = pps_program::program();
        let mut captures = Vec::new();
        while self.cycle < until {
            let phase = self.cycle % period;
            let pin = phase >= rise && phase < rise + width;
            let next = self.cycle - phase
                + if phase < rise {
                    rise
                } else if phase < rise + width {
                    rise + width
                } else {
                    period + rise
                };
            if (self.pc == 1 && !pin) || (self.pc == 7 && pin) {
                assert_eq!(program.code[1], 0x00c4);
                assert_eq!(program.code[2], 0x0041);
                assert_eq!(program.code[7], 0x00c9);
                assert_eq!(program.code[9], 0x0047);
                let loops = ((next - self.cycle) / 2)
                    .min((until - self.cycle) / 2)
                    .min(self.x as u64);
                if loops > 0 {
                    self.x -= loops as u32;
                    self.cycle += loops * 2;
                    continue;
                }
            }
            if self.pc == 5 && self.fifo.len() == 4 && !consume {
                self.stalled = true;
                self.cycle = until;
                break;
            }
            self.step(pin, &program);
            if consume {
                captures.append(&mut self.fifo);
            }
        }
        captures
    }
}

#[test]
fn actual_pio_program_24_hours_zero_reconstruction_error() {
    let mut m = Machine::default();
    let captures = m.advance(86401 * 100_000_000, 100_000_000, 1000, 10_000_000, true);
    assert_eq!(captures.len(), 86401);
    assert_eq!(m.irq_count, captures.len() as u64);
    assert!(!m.stalled);
    let (first, cycle) = captures[0];
    assert_eq!(
        pio_first(first, 0, cycle * 10 + 1000),
        Some((cycle * 10, 0))
    );
    let mut total = 0;
    let mut wraps = 0;
    for pair in captures.windows(2) {
        let elapsed = pio_elapsed(pair[0].0, pair[1].0);
        assert_eq!(elapsed, (pair[1].1 - pair[0].1) * 10);
        total += elapsed;
        wraps += usize::from(pair[1].0 > pair[0].0);
    }
    assert!(wraps > 1000);
    assert_eq!(total, (captures.last().unwrap().1 - cycle) * 10);
}

#[test]
fn pps_program_uses_a_different_wake_slot_from_wifi_irq_zero() {
    let program = pps_program::program();
    let instruction = program.code[6];
    assert_eq!(instruction >> 13, 6); // Actual assembled IRQ instruction.
    assert_eq!(instruction & 0x60, 0); // Neither WAIT nor CLEAR.
    let flag = (instruction & 7) as usize;
    assert_eq!(flag, pico_time_core::capture_ring::PPS_IRQ_INDEX);
    assert_ne!(
        flag, 0,
        "Wi-Fi PIO0 and PPS PIO1 share the HAL IRQ waker array"
    );
}

#[test]
fn hardware_instruction_samples_survive_dma_ring_wrap_with_identical_timestamps() {
    use pico_time_core::capture_ring::{Consumer, Status};
    let mut machine = Machine::default();
    let captures = machine.advance(3601 * 100_000_000, 100_000_000, 1000, 10_000_000, true);
    let mut ring = [0u32; 16];
    let mut consumer = Consumer::default();
    let base = 0x2000_0000;
    let mut previous = None;
    let mut timestamp = 0;
    for (i, (raw, cycle)) in captures.into_iter().enumerate() {
        let slot = i & 15;
        let producer = (i + 1) & 15;
        ring[slot] = raw;
        let observed = cycle * 10 + 1000;
        let address = base + producer as u32 * 4;
        let selected = consumer
            .inspect(
                observed,
                base,
                Status {
                    write_address: address,
                    busy: true,
                    bus_error: false,
                    fifo_stalled: false,
                },
            )
            .unwrap()
            .unwrap();
        let delivered = ring[selected as usize];
        consumer.commit(observed, base, address).unwrap();
        timestamp = if let Some(old) = previous {
            timestamp + pio_elapsed(old, delivered)
        } else {
            pio_first(delivered, 0, observed).unwrap().0
        };
        assert_eq!(timestamp, cycle * 10);
        previous = Some(delivered);
    }
}

#[test]
fn actual_pio_wrap_at_each_transition_and_pulse_width() {
    for seed in 0..160 {
        for width in 10..40 {
            let mut m = Machine::default();
            m.step(false, &pps_program::program());
            m.x = seed;
            let captures = m.advance(4000, 101, 7, width, true);
            assert!(captures.len() > 30);
            assert!(!m.stalled);
            for pair in captures.windows(2) {
                assert_eq!(
                    pio_elapsed(pair[0].0, pair[1].0),
                    (pair[1].1 - pair[0].1) * 10
                );
            }
        }
    }
}

#[test]
fn actual_pio_fifo_stall_requires_timebase_restart() {
    let mut m = Machine::default();
    m.advance(10_000, 1000, 100, 100, false);
    assert!(m.stalled);
    assert_eq!(m.fifo.len(), 4);
}
