//! Exclusive DMA1 owner. Hardware writes only this aligned UnsafeCell ring.
pub use super::pps_dma_ring::Ring;
use core::sync::atomic::{compiler_fence, Ordering};
use embassy_rp::{
    pac,
    peripherals::{DMA_CH1, PIO1},
    pio::{Config, StateMachine},
    Peri,
};
use embassy_time::{with_timeout, Duration, Timer};
use pico_time_core::capture_ring::{Consumer, Fault, FaultKind, Status};

pub struct Capture {
    _peripheral: Peri<'static, DMA_CH1>,
    ring: &'static Ring,
    consumer: Consumer,
}
impl Capture {
    pub fn new(peripheral: Peri<'static, DMA_CH1>, ring: &'static mut Ring) -> Self {
        // Channel 1 belongs exclusively to PPS, never the Wi-Fi DMA0 driver.
        // Endless transfers have no completion IRQ. This channel is absent
        // from the Wi-Fi DMA0 ISR; this task handles PPS bus faults itself.
        pac::DMA.inte(0).modify(|w| *w &= !(1 << 1));
        Self {
            _peripheral: peripheral,
            ring,
            consumer: Consumer::default(),
        }
    }
    fn registers(&self) -> pac::dma::Channel {
        pac::DMA.ch(1)
    }
    async fn stop(&mut self) {
        pac::DMA.chan_abort().write(|w| w.set_chan_abort(1 << 1));
        let stopped = with_timeout(Duration::from_millis(2), async {
            while self.registers().ctrl_trig().read().busy()
                || pac::DMA.chan_abort().read().chan_abort() & (1 << 1) != 0
            {
                Timer::after_micros(1).await;
            }
        })
        .await;
        // A non-quiescent DMA must never be allowed to write a reused ring.
        // Existing panic handling resets the appliance on a stuck controller.
        assert!(stopped.is_ok(), "PPS DMA would not quiesce");
        cortex_m::asm::dmb();
        compiler_fence(Ordering::SeqCst);
        pac::DMA.ints(0).write_value(1 << 1);
    }
    pub async fn restart(
        &mut self,
        sm: &mut StateMachine<'static, PIO1, 0>,
        cfg: &Config<'static, PIO1>,
    ) -> Option<u64> {
        sm.set_enable(false);
        self.stop().await;
        sm.clear_fifos();
        sm.restart();
        sm.set_config(cfg); // Also restores the program origin PC.
        sm.clkdiv_restart();
        pac::PIO1
            .irq()
            .write(|w| w.set_irq(1 << pico_time_core::capture_ring::PPS_IRQ_INDEX));
        let _ = sm.rx().stalled(); // RXSTALL is write-one-to-clear.
        self.consumer = Consumer::default();
        let registers = self.registers();
        registers.ctrl_trig().write(|w| {
            w.set_read_error(true);
            w.set_write_error(true);
        });
        registers.read_addr().write_value(sm.rx_fifo_ptr() as u32);
        registers
            .write_addr()
            .write_value(self.ring.address() as u32);
        registers
            .trans_count()
            .write_value(super::pps_dma_config::count());
        compiler_fence(Ordering::SeqCst);
        registers
            .ctrl_trig()
            .write_value(super::pps_dma_config::control(1, sm.rx_treq()));
        cortex_m::asm::dsb();
        // A short IRQ-masked bracket anchors the free-running PIO counter;
        // it never includes clock math, formatting or network operations.
        let (before, after) = cortex_m::interrupt::free(|_| {
            let before = super::now_ns();
            sm.set_enable(true);
            cortex_m::asm::dsb();
            (before, super::now_ns())
        });
        pico_time_core::capture_ring::start_anchor(before, after)
    }
    pub fn poll(
        &mut self,
        sm: &mut StateMachine<'static, PIO1, 0>,
        now: u64,
    ) -> Result<Option<u32>, Fault> {
        let registers = self.registers();
        let control = registers.ctrl_trig().read();
        let base = self.ring.address() as u32;
        let slot = self.consumer.inspect(
            now,
            base,
            Status {
                write_address: registers.write_addr().read(),
                busy: control.busy(),
                bus_error: control.ahb_error(),
                fifo_stalled: sm.rx().stalled(),
            },
        )?;
        let Some(slot) = slot else { return Ok(None) };
        cortex_m::asm::dmb();
        compiler_fence(Ordering::Acquire);
        let word = self.ring.read_word(slot).ok_or(Fault {
            kind: FaultKind::Address,
            backlog: false,
        })?;
        compiler_fence(Ordering::Acquire);
        cortex_m::asm::dmb();
        self.consumer
            .commit(super::now_ns(), base, registers.write_addr().read())?;
        let control = registers.ctrl_trig().read();
        if control.ahb_error() || !control.busy() {
            return Err(Fault {
                kind: if control.ahb_error() {
                    FaultKind::DmaBus
                } else {
                    FaultKind::DmaStopped
                },
                backlog: false,
            });
        }
        Ok(Some(word))
    }
}
