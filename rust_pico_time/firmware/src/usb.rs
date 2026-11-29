//! Silent by default. USB work runs asynchronously and never blocks PPS capture.
use core::fmt::Write as _;
use embassy_futures::join::join3;
use embassy_rp::{peripherals::USB, usb::Driver, Peri};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use embassy_time::{with_timeout, Duration, Timer};
use pico_time_core::usb_policy::{self, Reset};

static RESET: Signal<CriticalSectionRawMutex, Reset> = Signal::new();
struct Events;
impl super::usb_descriptors::Events for Events {
    fn configured(&mut self, configured: bool) {
        super::state(|s| s.usb_configured = configured);
    }
    fn reset_requested(&mut self, action: Reset) {
        super::state(|s| s.usb_reset_requests = s.usb_reset_requests.saturating_add(1));
        RESET.signal(action);
    }
}

async fn reset_task() {
    loop {
        let request = RESET.wait().await;
        // Let endpoint zero complete its status stage before restarting.
        Timer::after_millis(100).await;
        let plan = request.plan(embassy_rp::rom_data::rom_version_number());
        let _ = embassy_rp::rom_data::reboot(plan.flags, plan.delay_ms, plan.p0, plan.p1);
        // NO_RETURN_ON_SUCCESS: a returned call indicates a ROM refusal.
        super::state(|s| s.usb_reset_failures = s.usb_reset_failures.saturating_add(1));
    }
}

#[embassy_executor::task]
pub async fn task(usb: Peri<'static, USB>) {
    use embassy_rp::interrupt::USBCTRL_IRQ;
    // USB enumeration/traffic must not preempt UART, PIO/DMA or GPIO capture.
    // GPIO bank uses P3; RP2350 provides 16 priority levels.
    // This HAL version exposes only the four RP2040-style priority values.
    // Use RP2350's lowest implemented level (15) without changing other IRQs.
    const {
        assert!(embassy_rp::pac::NVIC_PRIO_BITS == 4);
    }
    // SAFETY: only this task writes USBCTRL_IRQ's atomic priority byte, before
    // Driver::new enables that IRQ. GPIO P3 maps to 0xc0, above USB's 0xf0.
    unsafe {
        cortex_m::Peripherals::steal()
            .NVIC
            .set_priority(USBCTRL_IRQ, 0xf0);
    }
    let mut chip = [0; 4];
    // SAFETY: initialized four-word output matches SYS_INFO_CHIP_INFO's
    // documented size; no flash access or destructive OTP operation occurs.
    let rc = unsafe { embassy_rp::rom_data::get_sys_info(chip.as_mut_ptr(), chip.len(), 1) };
    let serial = if rc == 4 {
        usb_policy::serial(chip)
    } else {
        None
    };
    super::state(|s| s.usb_serial_valid = serial.is_some());
    let mut buffers = super::usb_descriptors::Buffers::new();
    let mut handler = super::usb_descriptors::ResetHandler(Events);
    let (mut device, cdc) = super::usb_descriptors::build(
        Driver::new(usb, super::Irqs),
        serial.as_ref().map(|s| s.as_str()),
        &mut buffers,
        &mut handler,
    );
    let (mut tx, mut rx) = cdc.split();
    let receive = async {
        let mut packet = [0; 64];
        loop {
            rx.wait_connection().await;
            while let Ok(n) = rx.read_packet(&mut packet).await {
                // The C application has no USB input command or UART bridge.
                super::state(|s| s.usb_rx_bytes = s.usb_rx_bytes.saturating_add(n as u64));
            }
        }
    };
    let diagnostics = async {
        loop {
            Timer::after_secs(5).await;
            if !super::DEBUG_LOG || !tx.dtr() {
                continue;
            }
            let mut line = heapless::String::<256>::new();
            super::state(|s| {
                let at = super::now_ns();
                let _ = writeln!(
                    line,
                    "Pico-Time {} {} UTC={} stratum={} PPS={} UART={} HTTP={} SQW_IRQ={}",
                    env!("CARGO_PKG_VERSION"),
                    super::VARIANT,
                    s.clock.utc_ns(at).unwrap_or(0) / pico_time_core::NS,
                    s.clock.stratum(at),
                    s.clock.pulses,
                    s.uart.hardware_errors,
                    s.http_failures.total(),
                    s.rtc_sqw_capture.edges
                );
            });
            for packet in line.as_bytes().chunks(64) {
                if !matches!(
                    with_timeout(Duration::from_millis(250), tx.write_packet(packet)).await,
                    Ok(Ok(()))
                ) {
                    break;
                }
            }
            // CDC stream transfers ending at an exact packet boundary need a ZLP.
            if line.len().is_multiple_of(64) {
                let _ = with_timeout(Duration::from_millis(250), tx.write_packet(&[])).await;
            }
        }
    };
    let application = async {
        let _ = join3(receive, diagnostics, reset_task()).await;
    };
    let _ = embassy_futures::join::join(device.run(), application).await;
}
