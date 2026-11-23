//! SQW owns GPIO17 edge flags; Embassy continues to service all other GPIOs.
//! The linker wraps the HAL vector entry so capture runs before its dispatcher.
use core::cell::RefCell;
use embassy_rp::{
    gpio::{Input, Pull},
    pac,
    peripherals::PIN_17,
    Peri,
};
use embassy_sync::{
    blocking_mutex::{raw::CriticalSectionRawMutex, Mutex},
    signal::Signal,
};
use pico_time_core::sqw_capture::{self, Edge, Fault, Ingress, Statistics};

static INPUT: Mutex<CriticalSectionRawMutex, RefCell<Ingress>> =
    Mutex::new(RefCell::new(Ingress::new()));
static READY: Signal<CriticalSectionRawMutex, ()> = Signal::new();

// RP2350 atomic register aliases, matching the HAL's private RegExt helper.
// Only our edge-enable bits are touched; GPIO16 shares this register word.
fn change_enable(bits: u32, set: bool) {
    let reg = pac::IO_BANK0.int_proc(0).inte(sqw_capture::GROUP);
    let offset = if set { 0x2000 } else { 0x3000 };
    // SAFETY: this is an aligned RW IO_BANK0 register with documented SET/CLR
    // aliases. All users of this helper supply only GPIO17 edge bits.
    unsafe {
        (reg.as_ptr().cast::<u8>().add(offset).cast::<u32>()).write_volatile(bits);
    }
}

// This is the sole wrapper. No GPIO17 InputFuture may be used while active.
/// # Safety
/// Called as the GPIO bank interrupt vector through the linker wrapper. Only
/// core 0 captures SQW; other cores forward directly to the original HAL
/// dispatcher, which must remain linked and callable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn __wrap_IO_IRQ_BANK0() {
    unsafe extern "C" {
        fn __real_IO_IRQ_BANK0();
    }
    if pac::SIO.cpuid().read() != 0 {
        // The HAL initializes the GPIO vector on both cores. Only core 0
        // owns GPIO17; another core must never mask/ack its capture flags.
        unsafe {
            __real_IO_IRQ_BANK0();
        }
        return;
    }
    let bank = pac::IO_BANK0;
    let ints = bank.int_proc(0);
    let enabled = ints.inte(sqw_capture::GROUP).read().0 & sqw_capture::EDGE_MASK;
    // Keep the HAL dispatcher from consuming a GPIO17 event that arrives
    // during this handler. Raw edge latches remain active while masked.
    change_enable(enabled, false);
    let status = bank.intr(sqw_capture::GROUP).read().0;
    let events = (status & enabled) >> sqw_capture::SHIFT;
    if events != 0 {
        let at = super::now_ns();
        // W1C only our two edge bits; never consume another pin's event.
        bank.intr(sqw_capture::GROUP)
            .write_value(pac::io::regs::Int(events << sqw_capture::SHIFT));
        INPUT.lock(|s| s.borrow_mut().capture(at, events));
        READY.signal(());
    }
    // SAFETY: forward in the original IRQ context, after acknowledging only
    // GPIO17. The unmodified HAL retains GPIO16 level waits and all its wakers.
    unsafe {
        __real_IO_IRQ_BANK0();
    }
    // An edge latched since our W1C will pend a new interrupt after re-enable.
    change_enable(enabled, true);
}

pub struct Capture {
    _pin: Input<'static>,
}
impl Capture {
    pub fn new(pin: Peri<'static, PIN_17>) -> Self {
        let input = Input::new(pin, Pull::Up);
        cortex_m::interrupt::free(|_| {
            let bank = pac::IO_BANK0;
            bank.intr(sqw_capture::GROUP)
                .write_value(pac::io::regs::Int(sqw_capture::EDGE_MASK));
            change_enable(sqw_capture::EDGE_MASK, true);
        });
        Self { _pin: input }
    }
    pub async fn next(&mut self) -> (Result<Edge, Fault>, Statistics) {
        loop {
            let (result, stats) = INPUT.lock(|s| {
                let mut s = s.borrow_mut();
                (s.take(super::now_ns()), s.statistics)
            });
            match result {
                Ok(Some(edge)) => return (Ok(edge), stats),
                Err(fault) => return (Err(fault), stats),
                Ok(None) => READY.wait().await,
            }
        }
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        change_enable(sqw_capture::EDGE_MASK, false);
    }
}
