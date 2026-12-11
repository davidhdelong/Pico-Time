//! UBX payloads and decoders matching ubx.c. TIM-TP is diagnostic only;
//! neither port applies its quantization error to the physical PPS timestamp.
use crate::{epoch, gnss::Fix};
fn u16_at(p: &[u8], i: usize) -> u16 {
    u16::from_le_bytes(p[i..i + 2].try_into().unwrap())
}
fn u32_at(p: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(p[i..i + 4].try_into().unwrap())
}
fn i32_at(p: &[u8], i: usize) -> i32 {
    u32_at(p, i) as i32
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NavPvt {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub min: u8,
    pub sec: u8,
    pub valid: u8,
    pub time_accuracy_ns: u32,
    pub nano: i32,
    pub fix_type: u8,
    pub flags: u8,
    pub satellites: u8,
    pub longitude_1e7: i32,
    pub latitude_1e7: i32,
    pub height_msl_mm: i32,
    pub ground_speed_mm_s: i32,
    pub pdop_100: u16,
}
impl NavPvt {
    pub fn decode(p: &[u8]) -> Option<Self> {
        if p.len() < 92 {
            return None;
        }
        Some(Self {
            year: u16_at(p, 4),
            month: p[6],
            day: p[7],
            hour: p[8],
            min: p[9],
            sec: p[10],
            valid: p[11],
            time_accuracy_ns: u32_at(p, 12),
            nano: i32_at(p, 16),
            fix_type: p[20],
            flags: p[21],
            satellites: p[23],
            longitude_1e7: i32_at(p, 24),
            latitude_1e7: i32_at(p, 28),
            height_msl_mm: i32_at(p, 36),
            ground_speed_mm_s: i32_at(p, 60),
            pdop_100: u16_at(p, 76),
        })
    }
    pub fn has_position(&self) -> bool {
        self.flags & 1 != 0
            && self.fix_type >= 2
            && (-900_000_000..=900_000_000).contains(&self.latitude_1e7)
            && (-1_800_000_000..=1_800_000_000).contains(&self.longitude_1e7)
    }
    pub fn fix(&self) -> Option<Fix> {
        // C's UTC acceptance uses resolved UTC + gnssFixOK, independently of
        // navigation thresholds or fractional nano metadata. PPS sets phase.
        if self.valid & 7 != 7 || self.flags & 1 == 0 {
            return None;
        }
        Some(Fix {
            epoch: epoch(
                self.year, self.month, self.day, self.hour, self.min, self.sec,
            )?,
            lat_e7: self.latitude_1e7,
            lon_e7: self.longitude_1e7,
            position_valid: self.has_position(),
            satellites: self.satellites,
            accuracy_ns: self.time_accuracy_ns,
        })
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimTp {
    pub tow_ms: u32,
    pub tow_sub_ms: u32,
    pub q_err: i32,
    pub week: u16,
    pub flags: u8,
    pub ref_info: u8,
}
impl TimTp {
    pub fn decode(p: &[u8]) -> Option<Self> {
        if p.len() < 16 {
            return None;
        }
        Some(Self {
            tow_ms: u32_at(p, 0),
            tow_sub_ms: u32_at(p, 4),
            q_err: i32_at(p, 8),
            week: u16_at(p, 12),
            flags: p[14],
            ref_info: p[15],
        })
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NavSat {
    pub total: u8,
    pub used: u8,
    pub gps_total: u8,
    pub gps_used: u8,
    pub sbas_total: u8,
    pub sbas_used: u8,
    pub galileo_total: u8,
    pub galileo_used: u8,
    pub beidou_total: u8,
    pub beidou_used: u8,
    pub qzss_total: u8,
    pub qzss_used: u8,
    pub glonass_total: u8,
    pub glonass_used: u8,
}
impl NavSat {
    pub fn decode(p: &[u8]) -> Option<Self> {
        if p.len() < 8 || 8 + p[5] as usize * 12 > p.len() {
            return None;
        }
        let mut result = Self {
            total: p[5],
            ..Self::default()
        };
        for sv in p[8..8 + p[5] as usize * 12].as_chunks::<12>().0 {
            let used = u8::from(u32_at(sv, 8) & 8 != 0);
            result.used = result.used.saturating_add(used);
            let (total, count) = match sv[0] {
                0 => (&mut result.gps_total, &mut result.gps_used),
                1 => (&mut result.sbas_total, &mut result.sbas_used),
                2 => (&mut result.galileo_total, &mut result.galileo_used),
                3 => (&mut result.beidou_total, &mut result.beidou_used),
                5 => (&mut result.qzss_total, &mut result.qzss_used),
                6 => (&mut result.glonass_total, &mut result.glonass_used),
                _ => continue,
            };
            *total = total.saturating_add(1);
            *count = count.saturating_add(used);
        }
        Some(result)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Pvt(NavPvt),
    Satellites(NavSat),
    TimePulse(TimTp),
    Ack { accepted: bool, class: u8, id: u8 },
    Other(u8, u8, u16),
}
pub fn decode(class: u8, id: u8, p: &[u8]) -> Event {
    match (class, id) {
        (1, 7) => NavPvt::decode(p).map(Event::Pvt),
        (1, 0x35) => NavSat::decode(p).map(Event::Satellites),
        (0x0d, 1) => TimTp::decode(p).map(Event::TimePulse),
        (5, 0 | 1) if p.len() == 2 => Some(Event::Ack {
            accepted: id == 1,
            class: p[0],
            id: p[1],
        }),
        _ => None,
    }
    .unwrap_or(Event::Other(class, id, p.len() as u16))
}
