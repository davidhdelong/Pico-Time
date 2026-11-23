//! Optional health telemetry framing. It never supplies a clock reference.
use core::fmt::Write as _;

#[derive(Clone, Copy, Default)]
pub struct Counters {
    pub format_drops: u32,
    pub allocation_failures: u32,
    pub send_errors: u32,
    pub rtc_busy: u32,
    pub sent: u64,
}
impl Counters {
    pub const fn new() -> Self {
        Self {
            format_drops: 0,
            allocation_failures: 0,
            send_errors: 0,
            rtc_busy: 0,
            sent: 0,
        }
    }
}

#[derive(Default)]
pub struct Schedule {
    last_send_ns: u64,
    nonce: u32,
}
impl Schedule {
    pub fn poll(&mut self, now_ns: u64, ready: bool) -> Option<u32> {
        if !ready || now_ns.saturating_sub(self.last_send_ns) < 1_000_000_000 {
            return None;
        }
        self.last_send_ns = now_ns;
        self.nonce = self.nonce.wrapping_add(1);
        Some(self.nonce)
    }
}

pub fn directed_broadcast(address: [u8; 4], prefix: u8) -> Option<[u8; 4]> {
    if prefix > 32 {
        return None;
    }
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    Some((u32::from_be_bytes(address) | !mask).to_be_bytes())
}

/// Keep optional radio queries away from the next expected PPS LED event.
pub fn radio_diagnostics_window(now_ns: u64, last_pps_ns: u64) -> bool {
    if last_pps_ns == 0 {
        return true;
    }
    now_ns
        .checked_sub(last_pps_ns)
        .is_some_and(|age| age >= 1_500_000_000 || (200_000_000..700_000_000).contains(&age))
}

pub fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 != 0 { 0xedb8_8320 } else { 0 };
        }
    }
    !crc
}

/// C computes CRC over the open JSON prefix, before `,"crc":...}`.
pub fn finish<const N: usize>(
    prefix: &str,
    crc: bool,
    out: &mut heapless::String<N>,
) -> core::fmt::Result {
    out.clear();
    out.push_str(prefix).map_err(|_| core::fmt::Error)?;
    if crc {
        write!(out, ",\"crc\":\"{:08X}\"}}", crc32_ieee(prefix.as_bytes()))
    } else {
        out.push('}').map_err(|_| core::fmt::Error)
    }
}

#[cfg(test)]
mod tests {
    use super::Schedule;
    #[test]
    fn nonce_wraps_like_the_c_unsigned_counter() {
        let mut schedule = Schedule {
            last_send_ns: 0,
            nonce: u32::MAX,
        };
        assert_eq!(schedule.poll(1_000_000_000, true), Some(0));
        assert_eq!(schedule.poll(2_000_000_000, true), Some(1));
    }
}
