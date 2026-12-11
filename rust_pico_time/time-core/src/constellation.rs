//! Receiver-specific constellation configuration for the Pico.
pub const GPS: u8 = 1;
pub const BEIDOU: u8 = 2;
pub const GLONASS: u8 = 4;
pub const GALILEO: u8 = 8;
pub const QZSS: u8 = 16;
pub const SBAS: u8 = 32;
pub const NAVIC: u8 = 64;
pub const L76K_SUPPORTED: u8 = GPS | BEIDOU | GLONASS;
pub const F10_SUPPORTED: u8 = GPS | BEIDOU | GALILEO | QZSS | SBAS | NAVIC;

pub fn valid(mask: u8, f10: bool) -> bool {
    if f10 {
        mask & !F10_SUPPORTED == 0
            && mask & (GPS | BEIDOU | GALILEO) != 0
            && (mask & (QZSS | NAVIC) == 0 || mask & GPS != 0)
    } else {
        mask != 0 && mask & !L76K_SUPPORTED == 0
    }
}

pub fn l76k_command(mask: u8) -> Option<&'static str> {
    const MODES: [&str; 7] = [
        "PCAS04,1", "PCAS04,2", "PCAS04,3", "PCAS04,4", "PCAS04,5", "PCAS04,6", "PCAS04,7",
    ];
    valid(mask, false).then(|| MODES[usize::from(mask - 1)])
}

pub fn f10_payload(mask: u8) -> Option<[u8; 39]> {
    if !valid(mask, true) {
        return None;
    }
    let mut payload = [0; 39];
    payload[1] = 1; // CFG-VALSET version 0, RAM only.
    for (setting, (bit, key)) in payload[4..].chunks_exact_mut(5).zip([
        (GPS, 0x1031001fu32),
        (BEIDOU, 0x10310022),
        (GALILEO, 0x10310021),
        (QZSS, 0x10310024),
        (SBAS, 0x10310020),
        (NAVIC, 0x10310026),
        (0, 0x2005000c), // Keep the timepulse grid in UTC.
    ]) {
        setting[..4].copy_from_slice(&key.to_le_bytes());
        setting[4] = u8::from(mask & bit != 0);
    }
    Some(payload)
}
