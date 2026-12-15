//! Two-page EEPROM settings journals. A failed update never overwrites
//! the currently selected record.
use core::future::Future;

use crate::{broadcast::crc32_ieee, wwvb::Schedule};

pub const RECORD_BYTES: usize = 20;
pub type PageRecord = [u8; RECORD_BYTES];

pub trait Storage {
    fn read(&mut self, slot: usize) -> impl Future<Output = Option<PageRecord>>;
    fn write(&mut self, slot: usize, record: &PageRecord) -> impl Future<Output = ()>;
}

#[derive(Clone, Copy)]
struct Record {
    generation: u32,
    data: [u8; 8],
}

impl Record {
    fn encode(self, magic: &[u8; 4]) -> PageRecord {
        let mut bytes = [0; RECORD_BYTES];
        bytes[..4].copy_from_slice(magic);
        bytes[4..8].copy_from_slice(&self.generation.to_le_bytes());
        bytes[8..16].copy_from_slice(&self.data);
        let crc = crc32_ieee(&bytes[..16]);
        bytes[16..].copy_from_slice(&crc.to_le_bytes());
        bytes
    }

    fn decode(bytes: PageRecord, magic: &[u8; 4], valid: fn([u8; 8]) -> bool) -> Option<Self> {
        let data = bytes[8..16].try_into().unwrap();
        if &bytes[..4] != magic
            || !valid(data)
            || crc32_ieee(&bytes[..16]) != u32::from_le_bytes(bytes[16..].try_into().unwrap())
        {
            return None;
        }
        Some(Self {
            generation: u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
            data,
        })
    }
}

#[derive(Debug)]
pub struct RestoreError;

struct Journal {
    magic: &'static [u8; 4],
    valid: fn([u8; 8]) -> bool,
}

impl Journal {
    async fn latest(
        &self,
        storage: &mut impl Storage,
    ) -> Result<(Option<(usize, Record)>, bool), RestoreError> {
        let a = storage.read(0).await.ok_or(RestoreError)?;
        let b = storage.read(1).await.ok_or(RestoreError)?;
        let first = Record::decode(a, self.magic, self.valid);
        let second = Record::decode(b, self.magic, self.valid);
        let latest = match (first, second) {
            (Some(a), Some(b)) if (b.generation.wrapping_sub(a.generation) as i32) > 0 => {
                Some((1, b))
            }
            (Some(a), _) => Some((0, a)),
            (None, Some(b)) => Some((1, b)),
            (None, None) => None,
        };
        Ok((
            latest,
            a == [0xff; RECORD_BYTES] && b == [0xff; RECORD_BYTES],
        ))
    }

    async fn save(&self, storage: &mut impl Storage, data: [u8; 8]) -> bool {
        if !(self.valid)(data) {
            return false;
        }
        let Ok((current, _)) = self.latest(storage).await else {
            return false;
        };
        if current.is_some_and(|(_, record)| record.data == data) {
            return true;
        }
        let (slot, generation) = current.map_or((0, 0), |(slot, record)| {
            (1 - slot, record.generation.wrapping_add(1))
        });
        let bytes = Record { generation, data }.encode(self.magic);
        storage.write(slot, &bytes).await;
        // Even if the bus reported a write error, readback establishes the outcome.
        storage.read(slot).await == Some(bytes)
    }
}

fn decode_schedule(data: [u8; 8]) -> Option<Schedule> {
    let start = u16::from_le_bytes([data[0], data[1]]);
    let stop = u16::from_le_bytes([data[2], data[3]]);
    if start >= 1440 || stop >= 1440 || data[4] > 1 || data[5] > 1 || data[6..] != [0; 2] {
        return None;
    }
    Some(Schedule {
        start,
        stop,
        enabled: data[4] == 1,
        holdover: data[5] == 1,
    })
}

const WWVB: Journal = Journal {
    magic: b"WWV1",
    valid: |data| decode_schedule(data).is_some(),
};
const TRIGGER: Journal = Journal {
    magic: b"PPS1",
    valid: |data| data[0] <= 1 && data[1..] == [0; 7],
};

pub async fn restore(storage: &mut impl Storage) -> Option<Schedule> {
    try_restore(storage).await.ok().flatten()
}

pub async fn try_restore(storage: &mut impl Storage) -> Result<Option<Schedule>, RestoreError> {
    let (record, _) = WWVB.latest(storage).await?;
    Ok(record.and_then(|(_, record)| decode_schedule(record.data)))
}

pub async fn save(storage: &mut impl Storage, schedule: Schedule) -> bool {
    let mut data = [0; 8];
    data[..2].copy_from_slice(&schedule.start.to_le_bytes());
    data[2..4].copy_from_slice(&schedule.stop.to_le_bytes());
    data[4] = u8::from(schedule.enabled);
    data[5] = u8::from(schedule.holdover);
    WWVB.save(storage, data).await
}

/// Only an erased journal receives the factory default. Corrupt settings fail closed.
pub async fn restore_trigger(storage: &mut impl Storage) -> Result<bool, RestoreError> {
    let (record, erased) = TRIGGER.latest(storage).await?;
    record
        .map(|(_, record)| record.data[0] == 1)
        .or(erased.then_some(true))
        .ok_or(RestoreError)
}

pub async fn save_trigger(storage: &mut impl Storage, enabled: bool) -> bool {
    let mut data = [0; 8];
    data[0] = u8::from(enabled);
    TRIGGER.save(storage, data).await
}

const GNSS: Journal = Journal {
    magic: b"GNS1",
    valid: |data| data[0] != 0 && data[0] < 128 && data[1..] == [0; 7],
};

pub async fn restore_constellations(
    storage: &mut impl Storage,
) -> Result<Option<u8>, RestoreError> {
    let (record, erased) = GNSS.latest(storage).await?;
    match record {
        Some((_, record)) => Ok(Some(record.data[0])),
        None if erased => Ok(None),
        None => Err(RestoreError),
    }
}

pub async fn save_constellations(storage: &mut impl Storage, mask: u8) -> bool {
    let mut data = [0; 8];
    data[0] = mask;
    GNSS.save(storage, data).await
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum RtcType {
    #[default]
    Unknown = 0,
    Crystal = 1,
    Mems = 2,
}

impl RtcType {
    pub const fn from_byte(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Unknown),
            1 => Some(Self::Crystal),
            2 => Some(Self::Mems),
            _ => None,
        }
    }
}

const RTC_TYPE: Journal = Journal {
    magic: b"RTC1",
    valid: |data| RtcType::from_byte(data[0]).is_some() && data[1..] == [0; 7],
};

pub async fn restore_rtc_type(storage: &mut impl Storage) -> Result<RtcType, RestoreError> {
    let (record, _) = RTC_TYPE.latest(storage).await?;
    Ok(record.and_then(|(_, record)| RtcType::from_byte(record.data[0])).unwrap_or_default())
}

pub async fn save_rtc_type(storage: &mut impl Storage, profile: RtcType) -> bool {
    let mut data = [0; 8];
    data[0] = profile as u8;
    RTC_TYPE.save(storage, data).await
}
