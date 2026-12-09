//! Two-page journal for the WWVB schedule. A failed update never overwrites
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
    schedule: Schedule,
}

impl Record {
    fn encode(self) -> PageRecord {
        let mut bytes = [0; RECORD_BYTES];
        bytes[..4].copy_from_slice(b"WWV1");
        bytes[4..8].copy_from_slice(&self.generation.to_le_bytes());
        bytes[8..10].copy_from_slice(&self.schedule.start.to_le_bytes());
        bytes[10..12].copy_from_slice(&self.schedule.stop.to_le_bytes());
        bytes[12] = u8::from(self.schedule.enabled);
        // Existing WWV1 records have zero in this reserved byte.
        bytes[13] = u8::from(self.schedule.holdover);
        let crc = crc32_ieee(&bytes[..16]);
        bytes[16..].copy_from_slice(&crc.to_le_bytes());
        bytes
    }

    fn decode(bytes: PageRecord) -> Option<Self> {
        if &bytes[..4] != b"WWV1"
            || bytes[12] > 1
            || bytes[13] > 1
            || bytes[14..16] != [0; 2]
            || crc32_ieee(&bytes[..16]) != u32::from_le_bytes(bytes[16..].try_into().unwrap())
        {
            return None;
        }
        let start = u16::from_le_bytes(bytes[8..10].try_into().unwrap());
        let stop = u16::from_le_bytes(bytes[10..12].try_into().unwrap());
        if start >= 1440 || stop >= 1440 {
            return None;
        }
        Some(Self {
            generation: u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
            schedule: Schedule {
                enabled: bytes[12] == 1,
                holdover: bytes[13] == 1,
                start,
                stop,
            },
        })
    }
}

async fn latest(storage: &mut impl Storage) -> Result<Option<(usize, Record)>, ()> {
    let first = Record::decode(storage.read(0).await.ok_or(())?);
    let second = Record::decode(storage.read(1).await.ok_or(())?);
    Ok(match (first, second) {
        (Some(a), Some(b)) if (b.generation.wrapping_sub(a.generation) as i32) > 0 => Some((1, b)),
        (Some(a), _) => Some((0, a)),
        (None, Some(b)) => Some((1, b)),
        (None, None) => None,
    })
}

pub async fn restore(storage: &mut impl Storage) -> Option<Schedule> {
    try_restore(storage).await.ok().flatten()
}

#[derive(Debug)]
pub struct RestoreError;

pub async fn try_restore(storage: &mut impl Storage) -> Result<Option<Schedule>, RestoreError> {
    Ok(latest(storage)
        .await
        .map_err(|()| RestoreError)?
        .map(|(_, record)| record.schedule))
}

pub async fn save(storage: &mut impl Storage, schedule: Schedule) -> bool {
    if schedule.start >= 1440 || schedule.stop >= 1440 {
        return false;
    }
    let Ok(current) = latest(storage).await else {
        return false;
    };
    // Reading and validating both pages also verifies an unchanged save.
    if current.is_some_and(|(_, record)| record.schedule == schedule) {
        return true;
    }
    let (slot, generation) = current.map_or((0, 0), |(slot, record)| {
        (1 - slot, record.generation.wrapping_add(1))
    });
    let bytes = Record {
        generation,
        schedule,
    }
    .encode();
    storage.write(slot, &bytes).await;
    // Even if the bus reported a write error, readback establishes the outcome.
    storage.read(slot).await == Some(bytes)
}
