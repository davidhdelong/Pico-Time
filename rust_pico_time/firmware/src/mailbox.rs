//! Single-producer/single-consumer latest-value exchange with three buffers.
//! Each role owns one buffer; an atomic exchange transfers the third buffer.
//! Payload copies never mask interrupts, allocate, lock, or wait.
use core::{
    cell::{Cell, UnsafeCell},
    marker::PhantomData,
    mem::MaybeUninit,
    sync::atomic::{AtomicU8, Ordering},
};
const DIRTY: u8 = 4;
const INDEX: u8 = 3;
pub struct Mailbox<T: Copy + Send> {
    slots: [UnsafeCell<MaybeUninit<T>>; 3],
    middle: AtomicU8,
}
// SAFETY: split lends exactly one non-Sync producer and consumer. The producer
// exclusively owns back, the consumer exclusively owns front. Only an atomic
// acquire/release swap can transfer ownership through middle. Payload references
// never escape either role, and T is Copy+Send. An unread front is never accessed.
unsafe impl<T: Copy + Send> Sync for Mailbox<T> {}
impl<T: Copy + Send> Default for Mailbox<T> {
    fn default() -> Self {
        Self::new()
    }
}
impl<T: Copy + Send> Mailbox<T> {
    pub const fn new() -> Self {
        Self {
            slots: [const { UnsafeCell::new(MaybeUninit::uninit()) }; 3],
            middle: AtomicU8::new(1),
        }
    }
    pub fn split(&mut self) -> (Publisher<'_, T>, Subscriber<'_, T>) {
        // &mut self excludes any outstanding roles. Reset ownership even when
        // a previously split mailbox is reused after both roles were dropped.
        *self.middle.get_mut() = 1;
        (
            Publisher {
                shared: self,
                back: 2,
                _single: PhantomData,
            },
            Subscriber {
                shared: self,
                front: 0,
                _single: PhantomData,
            },
        )
    }
}
pub struct Publisher<'a, T: Copy + Send> {
    shared: &'a Mailbox<T>,
    back: u8,
    _single: PhantomData<Cell<()>>,
}
pub struct Subscriber<'a, T: Copy + Send> {
    shared: &'a Mailbox<T>,
    front: u8,
    _single: PhantomData<Cell<()>>,
}
impl<T: Copy + Send> Publisher<'_, T> {
    pub fn try_publish(&mut self, value: T) -> bool {
        // SAFETY: back belongs exclusively to this producer until its exchange.
        unsafe {
            (*self.shared.slots[self.back as usize].get()).write(value);
        }
        self.back = self.shared.middle.swap(self.back | DIRTY, Ordering::AcqRel) & INDEX;
        true
    }
}
impl<T: Copy + Send> Subscriber<'_, T> {
    pub fn try_read(&mut self) -> Option<T> {
        if self.shared.middle.load(Ordering::Acquire) & DIRTY == 0 {
            return None;
        }
        // Only this consumer clears DIRTY; concurrent publications can replace
        // the dirty middle with a newer dirty buffer, never with an older one.
        self.front = self.shared.middle.swap(self.front, Ordering::AcqRel) & INDEX;
        // SAFETY: the acquired dirty buffer is initialized and exclusively ours
        // until our next exchange. Return an owned Copy, never a borrowed view.
        Some(unsafe { (*self.shared.slots[self.front as usize].get()).assume_init_read() })
    }
}
