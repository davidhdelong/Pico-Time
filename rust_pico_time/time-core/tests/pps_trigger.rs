#[path = "../../firmware/src/pps_trigger.rs"]
mod pps_trigger;

use pio::{Instruction, InstructionOperands, SetDestination, WaitSource};

#[test]
fn hardware_trigger_ignores_partial_startup_pulse_and_tracks_both_edges() {
    // Exercise the assembled program with both the default and a remapped PPS.
    for gpio in [16, 19, 28] {
        let program = pps_trigger::program(gpio);
        let mut pc = 0;
        let mut output = false;
        for (input, expected) in [
            (true, false),
            (false, false),
            (true, true),
            (true, true),
            (false, false),
            (true, true),
            (false, false),
        ] {
            // Run enough PIO cycles to settle at the next WAIT instruction.
            for _ in 0..4 {
                let instruction = Instruction::decode(program.code[pc], program.side_set).unwrap();
                match instruction.operands {
                    InstructionOperands::WAIT {
                        polarity,
                        source: WaitSource::GPIO,
                        index,
                        relative: false,
                    } => {
                        assert_eq!(index, gpio);
                        if u8::from(input) != polarity {
                            break;
                        }
                    }
                    InstructionOperands::SET {
                        destination: SetDestination::PINS,
                        data,
                    } => output = data == 1,
                    _ => panic!("unexpected PPS program instruction"),
                }
                pc = if pc == usize::from(program.wrap.source) {
                    usize::from(program.wrap.target)
                } else {
                    pc + 1
                };
            }
            assert_eq!(output, expected);
        }
    }
}

#[test]
fn trigger_setting_routes_accept_only_explicit_boolean_puts() {
    use pico_time_core::http_request::{Decoder, Route};

    for (request, expected) in [
        ("PUT /api/pps-trigger/0 HTTP/1.1", Route::PpsTrigger(false)),
        ("PUT /api/pps-trigger/1 HTTP/1.0", Route::PpsTrigger(true)),
        ("PUT /api/pps-trigger/2 HTTP/1.1", Route::BadRequest),
        ("PUT /api/pps-trigger/1/0 HTTP/1.1", Route::BadRequest),
        ("GET /api/pps-trigger/1 HTTP/1.1", Route::NotFound),
    ] {
        let mut decoder = Decoder::new();
        assert_eq!(decoder.feed(request.as_bytes()), None);
        assert_eq!(decoder.feed(b"\r\nHost: pico\r\n"), None);
        assert_eq!(decoder.feed(b"\r\n"), Some(expected));
    }
}
