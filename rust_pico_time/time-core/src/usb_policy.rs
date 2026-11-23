//! Pico SDK-compatible USB identity/reset decoding, independent of hardware.
pub const VID: u16 = 0x2e8a;
pub const PID: u16 = 0x0009; // Pico SDK CDC on RP2350 (RP2040 uses 0x000a).
pub const CDC_INTERFACE: u16 = 0;
pub const RESET_INTERFACE: u16 = 2;
pub const RESET_GUID: &str = "{bc7398c1-73cd-4cb7-98b8-913a8fca7bf6}";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reset {
    Bootsel {
        disable: u8,
        gpio: Option<u8>,
        active_low: bool,
    },
    Flash,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub flags: u32,
    pub delay_ms: u32,
    pub p0: u32,
    pub p1: u32,
}
impl Reset {
    pub fn plan(self, rom_version: u8) -> Plan {
        match self {
            Self::Flash => Plan {
                flags: 0x100,
                delay_ms: 100,
                p0: 0,
                p1: 0,
            },
            Self::Bootsel {
                disable,
                gpio,
                active_low,
            } => Plan {
                // Pico SDK's RP2350 A2 activity-LED workaround boots the ROM
                // in RISC-V mode only when an activity pin was requested.
                flags: 0x102
                    | if rom_version == 2 && gpio.is_some() {
                        0x20
                    } else {
                        0
                    },
                delay_ms: 10,
                p0: (disable & 3) as u32
                    | if gpio.is_some() {
                        0x20 | if active_low { 0x10 } else { 0 }
                    } else {
                        0
                    },
                p1: gpio.map_or(u32::MAX, u32::from),
            },
        }
    }
}

pub fn decode(
    bm_request_type: u8,
    request: u8,
    value: u16,
    index: u16,
    length: u16,
    data: &[u8],
) -> Option<Reset> {
    if bm_request_type == 0x21
        && request == 0x20
        && value == 0
        && index == CDC_INTERFACE
        && length == 7
        && data.len() == 7
    {
        return (u32::from_le_bytes(data[..4].try_into().unwrap()) == 1200).then_some(
            Reset::Bootsel {
                disable: 0,
                gpio: None,
                active_low: false,
            },
        );
    }
    if bm_request_type != 0x41 || index != RESET_INTERFACE || length != 0 || !data.is_empty() {
        return None;
    }
    match request {
        1 => Some(Reset::Bootsel {
            disable: (value & 3) as u8,
            gpio: (value & 0x100 != 0).then_some((value >> 9) as u8),
            active_low: value & 0x80 != 0,
        }),
        2 => Some(Reset::Flash),
        _ => None,
    }
}

/// RP2350 SDK unique-ID byte order: words 3 then 2, high nibble first.
pub fn serial(words: [u32; 4]) -> Option<heapless::String<16>> {
    if words[0] & 1 == 0 {
        return None;
    }
    use core::fmt::Write as _;
    let mut out = heapless::String::new();
    let _ = write!(out, "{:08X}{:08X}", words[3], words[2]);
    Some(out)
}
