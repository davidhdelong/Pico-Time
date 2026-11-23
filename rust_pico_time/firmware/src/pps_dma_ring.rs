//! Fixed allocation shared with DMA through raw addresses, never word references.
use core::{cell::UnsafeCell, ptr};
use pico_time_core::capture_ring;

#[repr(C, align(64))]
pub struct Ring {
    words: UnsafeCell<[u32; capture_ring::WORDS]>,
}
impl Default for Ring {
    fn default() -> Self {
        Self::new()
    }
}
impl Ring {
    pub const fn new() -> Self {
        Self {
            words: UnsafeCell::new([0; capture_ring::WORDS]),
        }
    }
    pub fn address(&self) -> *mut u32 {
        self.words.get().cast()
    }
    pub fn read_word(&self, slot: u8) -> Option<u32> {
        if slot as usize >= capture_ring::WORDS {
            return None;
        }
        // SAFETY: the checked word belongs to this live, initialized ring.
        // No Rust word references exist. The driver establishes DMA ordering
        // before this volatile read and validates the producer again after it.
        Some(unsafe { ptr::read_volatile(self.address().add(slot as usize)) })
    }
}
