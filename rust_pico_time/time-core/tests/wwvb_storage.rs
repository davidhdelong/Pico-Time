use pico_time_core::{
    wwvb::Schedule,
    wwvb_storage::{self, PageRecord, Storage, RECORD_BYTES},
};
use std::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

struct Memory {
    slots: [PageRecord; 2],
    reads: Vec<usize>,
    writes: Vec<usize>,
    torn_write: bool,
    read_failure: Option<usize>,
    lose_verification_read: bool,
}

impl Memory {
    fn blank() -> Self {
        Self {
            slots: [[0xff; RECORD_BYTES]; 2],
            reads: vec![],
            writes: vec![],
            torn_write: false,
            read_failure: None,
            lose_verification_read: false,
        }
    }
}

impl Storage for Memory {
    async fn read(&mut self, slot: usize) -> Option<PageRecord> {
        self.reads.push(slot);
        (self.read_failure != Some(slot)).then_some(self.slots[slot])
    }

    async fn write(&mut self, slot: usize, record: &PageRecord) {
        self.writes.push(slot);
        if self.torn_write {
            self.slots[slot][..10].copy_from_slice(&record[..10]);
        } else {
            self.slots[slot] = *record;
        }
        if self.lose_verification_read {
            self.read_failure = Some(slot);
        }
    }
}

fn run<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected mock I/O wait"),
    }
}

const OVERNIGHT: Schedule = Schedule {
    enabled: true,
    holdover: false,
    start: 1320,
    stop: 360,
};
const DISABLED: Schedule = Schedule {
    enabled: false,
    ..OVERNIGHT
};

#[test]
fn legacy_schedule_and_holdover_switch_survive_reboot() {
    // WWV1 page from the old layout with generation zero and reserved bytes zero.
    let mut chip = Memory::blank();
    chip.slots[0][..16].copy_from_slice(b"WWV1\0\0\0\0\x28\x05\x68\x01\x01\0\0\0");
    let crc = pico_time_core::broadcast::crc32_ieee(&chip.slots[0][..16]);
    chip.slots[0][16..].copy_from_slice(&crc.to_le_bytes());
    assert_eq!(run(wwvb_storage::restore(&mut chip)), Some(OVERNIGHT));

    let opted_in = Schedule {
        holdover: true,
        ..OVERNIGHT
    };
    chip.torn_write = true;
    assert!(!run(wwvb_storage::save(&mut chip, opted_in)));
    assert_eq!(run(wwvb_storage::restore(&mut chip)), Some(OVERNIGHT));
    chip.torn_write = false;
    assert!(run(wwvb_storage::save(&mut chip, opted_in)));
    assert_eq!(run(wwvb_storage::restore(&mut chip)), Some(opted_in));
    assert!(run(wwvb_storage::save(&mut chip, OVERNIGHT)));
    assert_eq!(run(wwvb_storage::restore(&mut chip)), Some(OVERNIGHT));
}

#[test]
fn empty_and_unchanged_saves_read_back_without_extra_writes() {
    let mut chip = Memory::blank();
    assert_eq!(run(wwvb_storage::restore(&mut chip)), None);
    chip.reads.clear();
    assert!(run(wwvb_storage::save(&mut chip, OVERNIGHT)));
    assert_eq!(chip.writes, [0]);
    assert_eq!(chip.reads, [0, 1, 0]);
    assert_eq!(run(wwvb_storage::restore(&mut chip)), Some(OVERNIGHT));
    chip.reads.clear();
    assert!(run(wwvb_storage::save(&mut chip, OVERNIGHT)));
    assert_eq!(chip.reads, [0, 1]);
    assert_eq!(chip.writes, [0]);
}

#[test]
fn torn_write_fails_verification_and_reboot_loads_previous_record() {
    let mut chip = Memory::blank();
    assert!(run(wwvb_storage::save(&mut chip, OVERNIGHT)));
    let previous = chip.slots[0];
    chip.torn_write = true;
    assert!(!run(wwvb_storage::save(&mut chip, DISABLED)));
    assert_eq!(chip.writes, [0, 1]);
    assert_eq!(chip.slots[0], previous);
    assert_eq!(run(wwvb_storage::restore(&mut chip)), Some(OVERNIGHT));

    chip.torn_write = false;
    assert!(run(wwvb_storage::save(&mut chip, DISABLED)));
    assert_eq!(run(wwvb_storage::restore(&mut chip)), Some(DISABLED));
    chip.slots[1][16] ^= 1;
    assert_eq!(run(wwvb_storage::restore(&mut chip)), Some(OVERNIGHT));
}

#[test]
fn unreadable_storage_cannot_confirm_a_save() {
    let mut chip = Memory::blank();
    chip.read_failure = Some(0);
    assert_eq!(run(wwvb_storage::restore(&mut chip)), None);
    assert!(!run(wwvb_storage::save(&mut chip, OVERNIGHT)));
    assert!(chip.writes.is_empty());

    chip.read_failure = None;
    chip.lose_verification_read = true;
    assert!(!run(wwvb_storage::save(&mut chip, OVERNIGHT)));
    assert_eq!(chip.writes, [0]);
    // A retried save can verify a record that reached EEPROM before the
    // first readback failed. It needs no second programming cycle.
    chip.read_failure = None;
    assert!(run(wwvb_storage::save(&mut chip, OVERNIGHT)));
    assert_eq!(chip.writes, [0]);
}

#[test]
fn startup_read_error_is_distinct_from_empty_and_can_be_retried() {
    let mut chip = Memory::blank();
    assert_eq!(run(wwvb_storage::try_restore(&mut chip)).unwrap(), None);
    assert!(run(wwvb_storage::save(&mut chip, OVERNIGHT)));
    chip.read_failure = Some(1);
    assert!(run(wwvb_storage::try_restore(&mut chip)).is_err());
    chip.read_failure = None;
    assert_eq!(
        run(wwvb_storage::try_restore(&mut chip)).unwrap(),
        Some(OVERNIGHT)
    );
}

#[test]
fn trigger_default_disable_reboot_and_unchanged_save() {
    let mut chip = Memory::blank();
    assert!(run(wwvb_storage::restore_trigger(&mut chip)).unwrap());
    assert!(chip.writes.is_empty());

    chip.reads.clear();
    assert!(run(wwvb_storage::save_trigger(&mut chip, false)));
    assert_eq!(chip.writes, [0]);
    assert_eq!(chip.reads, [0, 1, 0]);
    assert!(!run(wwvb_storage::restore_trigger(&mut chip)).unwrap());
    assert!(run(wwvb_storage::save_trigger(&mut chip, false)));
    assert_eq!(chip.writes, [0]);
    assert_eq!(run(wwvb_storage::restore(&mut chip)), None);
}

#[test]
fn trigger_write_failure_preserves_disable_and_corruption_fails_closed() {
    let mut chip = Memory::blank();
    assert!(run(wwvb_storage::save_trigger(&mut chip, false)));
    chip.torn_write = true;
    assert!(!run(wwvb_storage::save_trigger(&mut chip, true)));
    assert!(!run(wwvb_storage::restore_trigger(&mut chip)).unwrap());

    chip.read_failure = Some(1);
    assert!(run(wwvb_storage::restore_trigger(&mut chip)).is_err());
    assert!(!run(wwvb_storage::save_trigger(&mut chip, true)));
    chip.read_failure = None;
    chip.slots[0][16] ^= 1;
    assert!(run(wwvb_storage::restore_trigger(&mut chip)).is_err());
    chip.torn_write = false;
    assert!(run(wwvb_storage::save_trigger(&mut chip, true)));
    assert!(run(wwvb_storage::restore_trigger(&mut chip)).unwrap());
}

#[test]
fn constellation_selection_reboots_and_verified_saves_preserve_the_previous_slot() {
    let mut chip = Memory::blank();
    assert_eq!(run(wwvb_storage::restore_constellations(&mut chip)).unwrap(), None);
    assert!(!run(wwvb_storage::save_constellations(&mut chip, 0)));
    assert!(run(wwvb_storage::save_constellations(&mut chip, 1)));
    assert_eq!(run(wwvb_storage::restore_constellations(&mut chip)).unwrap(), Some(1));
    assert_eq!(run(wwvb_storage::restore(&mut chip)), None);
    assert!(run(wwvb_storage::save_constellations(&mut chip, 1)));
    assert_eq!(chip.writes, [0]);
    chip.torn_write = true;
    assert!(!run(wwvb_storage::save_constellations(&mut chip, 43)));
    assert_eq!(run(wwvb_storage::restore_constellations(&mut chip)).unwrap(), Some(1));
    chip.torn_write = false;
    assert!(run(wwvb_storage::save_constellations(&mut chip, 43)));
    assert_eq!(run(wwvb_storage::restore_constellations(&mut chip)).unwrap(), Some(43));
}

#[test]
fn rtc_profile_verifies_and_preserves_last_good_selection() {
    use wwvb_storage::{restore_rtc_type, save_rtc_type, RtcType};
    let mut memory = Memory::blank();
    assert_eq!(run(restore_rtc_type(&mut memory)).unwrap(), RtcType::Unknown);
    assert!(run(save_rtc_type(&mut memory, RtcType::Mems)));
    assert_eq!(run(restore_rtc_type(&mut memory)).unwrap(), RtcType::Mems);
    memory.torn_write = true;
    assert!(!run(save_rtc_type(&mut memory, RtcType::Crystal)));
    assert_eq!(run(restore_rtc_type(&mut memory)).unwrap(), RtcType::Mems);
    memory.slots = [[0xff; RECORD_BYTES]; 2];
    assert_eq!(run(restore_rtc_type(&mut memory)).unwrap(), RtcType::Unknown);
}
