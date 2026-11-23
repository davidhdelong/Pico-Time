//! UTC error budgets and NTP wire-quality policy, ported from ntp_uncertainty.c.
use crate::{timing::Quality, NS};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Uncertainty {
    pub age_ns: u64,
    pub capture_ns: u64,
    pub phase_ns: u64,
    pub growth_ns: u64,
    pub margin_ns: u64,
    pub slew_ns: u64,
    pub total_ns: u64,
    pub frequency_uncertainty_ppm: f64,
    pub placement_window_ns: u64,
    pub placement_offset_ns: i64,
    pub placement_valid: bool,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct EdgeBracket {
    pub low_ns: u64,
    pub high_ns: u64,
}
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub bound_ns: u64,
    pub window_ns: u64,
    pub offset_ns: i64,
    pub valid: bool,
}
pub fn placement(timestamp: u64, brackets: &[EdgeBracket; 2]) -> Placement {
    let mut result = Placement {
        bound_ns: u64::MAX,
        window_ns: 0,
        offset_ns: 0,
        valid: false,
    };
    for b in brackets {
        if b.low_ns == 0 || b.high_ns < b.low_ns || b.high_ns - b.low_ns >= 500_000_000 {
            continue;
        }
        let bound = timestamp
            .abs_diff(b.low_ns)
            .max(timestamp.abs_diff(b.high_ns));
        if bound < 500_000_000 && bound < result.bound_ns {
            let mid = b.low_ns + (b.high_ns - b.low_ns) / 2;
            result = Placement {
                bound_ns: bound,
                window_ns: b.high_ns - b.low_ns,
                offset_ns: if timestamp >= mid {
                    (timestamp - mid) as i64
                } else {
                    -((mid - timestamp) as i64)
                },
                valid: true,
            };
        }
    }
    result
}
pub fn dispersion_from_ns(ns: u64) -> u32 {
    ((ns as u128 * 65536).div_ceil(NS as u128)).min(u32::MAX as u128) as u32
}
pub fn dispersion_to_ns(raw: u32) -> u64 {
    (raw as u64 * NS as u64).div_ceil(65536)
}

pub fn coarse(age: u64, valid: bool, slew: i64) -> Uncertainty {
    let mut u = Uncertainty {
        age_ns: age,
        margin_ns: NS as u64,
        growth_ns: age,
        slew_ns: slew.unsigned_abs(),
        ..Default::default()
    };
    u.total_ns = if valid {
        u.margin_ns.saturating_add(u.growth_ns)
    } else {
        u64::MAX
    };
    u.total_ns = u.total_ns.saturating_add(u.slew_ns);
    u
}
pub fn pps(
    age: u64,
    capture: u64,
    rms: u64,
    mad: u64,
    innovation: i64,
    samples: u32,
    slew: i64,
) -> Uncertainty {
    let phase = rms
        .saturating_mul(4)
        .max(mad.saturating_mul(6))
        .max(innovation.unsigned_abs());
    let ppm = (phase as f64 / 1000.).max(if samples >= 60 { 15. } else { 5000. });
    let growth = libm::ceil(age as f64 * ppm / 1e6);
    let growth = if !growth.is_finite() || growth >= u64::MAX as f64 {
        u64::MAX
    } else {
        growth as u64
    };
    let slew = slew.unsigned_abs();
    Uncertainty {
        age_ns: age,
        capture_ns: capture,
        phase_ns: phase,
        growth_ns: growth,
        margin_ns: 100_000,
        slew_ns: slew,
        total_ns: capture
            .saturating_add(phase)
            .saturating_add(growth)
            .saturating_add(100_000)
            .saturating_add(slew),
        frequency_uncertainty_ppm: ppm,
        ..Default::default()
    }
}

pub fn response_header(
    packet: &mut [u8; 48],
    rx: Quality,
    tx: Quality,
    rx_valid: bool,
    tx_valid: bool,
    rx_uncertainty: u64,
    tx_uncertainty: u64,
) {
    let changed = !rx_valid
        || !tx_valid
        || rx != tx
        || rx_uncertainty == u64::MAX
        || tx_uncertainty == u64::MAX;
    let quality = if changed { Quality::None } else { tx };
    let mut dispersion = rx_uncertainty.max(tx_uncertainty);
    if changed {
        dispersion = dispersion.max(4_000_000_000);
        packet[16..24].fill(0);
    }
    packet[0] = if quality.stratum() < 16 { 0x24 } else { 0xe4 };
    packet[1] = quality.stratum();
    packet[2] = 6;
    packet[3] = if quality == Quality::Pps {
        (-20i8) as u8
    } else {
        (-10i8) as u8
    };
    packet[4..8].fill(0);
    packet[8..12].copy_from_slice(&dispersion_from_ns(dispersion).to_be_bytes());
    packet[12..16].copy_from_slice(quality.refid());
}
