//! Dedicated GPS UART ingress. Embassy configures and owns UART/pins; only this
//! handler reads RXDR. The task uses TXDR/baud control and never HAL RX reads.
use core::cell::RefCell;
use embassy_rp::{
    interrupt::typelevel::{Binding, Handler, Interrupt},
    pac,
    uart::{self, Config},
    Peri,
};
use embassy_sync::{
    blocking_mutex::{raw::CriticalSectionRawMutex, Mutex},
    channel::Channel,
    signal::Signal,
};
use embassy_time::{with_timeout, Duration, Timer};
use pico_time_core::serial::{Ingress, StampedByte, Statistics};

static INPUT: Mutex<CriticalSectionRawMutex, RefCell<Ingress>> =
    Mutex::new(RefCell::new(Ingress::configuring()));
static QUEUE: Channel<CriticalSectionRawMutex, StampedByte, 4096> = Channel::new();
static READY: Signal<CriticalSectionRawMutex, ()> = Signal::new();
type GpsIrq = <crate::GpsUart as uart::Instance>::Interrupt;

fn registers() -> pac::uart::Uart {
    if crate::GPS_UART_INDEX == 0 {
        pac::UART0
    } else {
        pac::UART1
    }
}

pub struct RxInterrupt;
impl Handler<GpsIrq> for RxInterrupt {
    unsafe fn on_interrupt() {
        let r = registers();
        let status = r.uartris().read();
        let mut word_error = false;
        while !r.uartfr().read().rxfe() {
            let word = r.uartdr().read().0 as u16;
            // Match the C IRQ's arrival anchor, before any task/queue delay.
            let at = super::now_ns();
            word_error |= word & 0x0f00 != 0;
            INPUT.lock(|input| {
                let mut input = input.borrow_mut();
                if let Some(byte) = input.word(word, at) {
                    if QUEUE.try_send(byte).is_err() {
                        input.overflow();
                    }
                }
            });
        }
        let error = status.feris() || status.peris() || status.beris() || status.oeris();
        if error && !word_error {
            INPUT.lock(|s| s.borrow_mut().hardware_error());
        }
        if error || word_error {
            r.uartrsr().write_value(pac::uart::regs::Uartrsr(0));
        }
        r.uarticr().write(|w| {
            w.set_rtic(true);
            w.set_feic(status.feris());
            w.set_peic(status.peris());
            w.set_beic(status.beris());
            w.set_oeic(status.oeris());
        });
        READY.signal(());
    }
}
pub fn statistics() -> Statistics {
    INPUT.lock(|s| s.borrow().statistics)
}

pub struct TimestampedUart {
    hardware: uart::Uart<'static, uart::Blocking>,
}
impl TimestampedUart {
    fn discard_startup(&mut self) {
        let r = registers();
        INPUT.lock(|input| {
            let mut input = input.borrow_mut();
            while !r.uartfr().read().rxfe() {
                input.startup_word(r.uartdr().read().0 as u16);
            }
            input.startup_flags(r.uartrsr().read().0 as u8);
        });
        r.uartrsr().write_value(pac::uart::regs::Uartrsr(0));
        r.uarticr().write_value(pac::uart::regs::Uarticr(0x7ff));
    }
    pub async fn new(
        uart: Peri<'static, crate::GpsUart>,
        tx: Peri<'static, impl uart::TxPin<crate::GpsUart>>,
        rx: Peri<'static, impl uart::RxPin<crate::GpsUart>>,
        _binding: impl Binding<GpsIrq, RxInterrupt>,
        config: Config,
    ) -> Self {
        GpsIrq::disable();
        let hardware = uart::Uart::new_blocking(uart, tx, rx, config);
        let mut driver = Self { hardware };
        let r = registers();
        let control = r.uartcr().read();
        r.uartcr().modify(|w| {
            w.set_uarten(false);
            w.set_rxe(false);
            w.set_txe(false);
        });
        // PL011 requires existing character activity to finish before changing
        // FIFO mode. No global interrupt mask while waiting these 15 bits.
        Timer::after_micros(15_000_000u64.div_ceil(config.baudrate as u64)).await;
        r.uartlcr_h().modify(|w| w.set_fen(false));
        driver.discard_startup();
        r.uartcr().write_value(control);
        r.uartimsc().write_value(pac::uart::regs::Uartimsc(0));
        GpsIrq::unpend();
        driver
    }
    pub fn start_receive(&mut self) {
        assert!(!statistics().receiving, "RX already configured");
        self.discard_startup();
        INPUT.lock(|s| {
            QUEUE.clear();
            assert!(s.borrow_mut().start_receive(super::now_ns()));
        });
        let r = registers();
        r.uartimsc().write(|w| {
            w.set_rxim(true);
            w.set_rtim(true);
            w.set_feim(true);
            w.set_peim(true);
            w.set_beim(true);
            w.set_oeim(true);
        });
        GpsIrq::unpend();
        // The typed binding above proves the vector runs our sole RX owner.
        unsafe {
            GpsIrq::enable();
        }
    }
    pub fn set_baudrate(&mut self, baudrate: u32) {
        GpsIrq::disable();
        assert!(!statistics().receiving, "baud changes are startup-only");
        self.discard_startup();
        // Startup-only HAL change retains FEN=false. Its short baud settle
        // delay leaves other interrupt sources enabled.
        self.hardware.set_baudrate(baudrate);
        self.discard_startup();
        INPUT.lock(|s| {
            QUEUE.clear();
            s.borrow_mut().recovered();
        });
        GpsIrq::unpend();
    }
    pub async fn receive(&mut self) -> Result<StampedByte, ()> {
        loop {
            let next = INPUT.lock(|s| {
                let mut input = s.borrow_mut();
                if input.dropping {
                    // Queue purge and fault acknowledgement are atomic against
                    // RX IRQ. No old partial frame survives a missing byte.
                    QUEUE.clear();
                    input.recovered();
                    Some(Err(()))
                } else if let Ok(byte) = QUEUE.try_receive() {
                    input.consumed(byte, super::now_ns());
                    Some(Ok(byte))
                } else {
                    None
                }
            });
            if let Some(next) = next {
                return next;
            }
            READY.wait().await;
        }
    }
    pub async fn write_all(&mut self, data: &[u8]) -> Result<(), ()> {
        with_timeout(Duration::from_secs(2), async {
            for &byte in data {
                while registers().uartfr().read().txff() {
                    Timer::after_micros(20).await;
                }
                registers().uartdr().write(|w| w.set_data(byte));
            }
        })
        .await
        .map_err(|_| ())
    }
    pub async fn flush(&mut self) -> Result<(), ()> {
        with_timeout(Duration::from_secs(2), async {
            while !registers().uartfr().read().txfe() || registers().uartfr().read().busy() {
                Timer::after_micros(20).await;
            }
        })
        .await
        .map_err(|_| ())
    }
}
