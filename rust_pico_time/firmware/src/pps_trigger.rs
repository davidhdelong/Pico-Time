//! Optional electrical copy of the receiver's PPS on a header pin.
use pio::{Assembler, SetDestination, WaitSource};

pub fn program(pps_gpio: u8) -> pio::Program<32> {
    let mut asm = Assembler::new();
    // Start low, ignoring a partial pulse if initialized while PPS is high.
    asm.wait(0, WaitSource::GPIO, pps_gpio, false);
    let mut start = asm.label();
    let mut end = asm.label();
    asm.bind(&mut start);
    asm.wait(1, WaitSource::GPIO, pps_gpio, false);
    asm.set(SetDestination::PINS, 1);
    asm.wait(0, WaitSource::GPIO, pps_gpio, false);
    asm.set(SetDestination::PINS, 0);
    asm.bind(&mut end);
    asm.assemble_with_wrap(end, start)
}
