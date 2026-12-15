//! TM1637 uses open drain data on the existing GP14/GP15 connection.
use embassy_rp::gpio::{Flex, Output, Pull};
use embassy_time::Timer;
use embassy_time::{with_timeout, Duration};
#[cfg(not(feature = "wwvb-client"))]
use pico_time_core::indicators::Indicators;
use pico_time_core::{
    indicators::Mode,
    timezone,
};

async fn pause() {
    Timer::after_micros(5).await;
}
fn release(data: &mut Flex<'static>) {
    data.set_as_input();
}
fn low(data: &mut Flex<'static>) {
    data.set_low();
    data.set_as_output();
}

async fn start(clk: &mut Output<'static>, data: &mut Flex<'static>) {
    release(data);
    clk.set_high();
    pause().await;
    low(data);
    pause().await;
    clk.set_low();
}
async fn stop(clk: &mut Output<'static>, data: &mut Flex<'static>) {
    clk.set_low();
    low(data);
    pause().await;
    clk.set_high();
    pause().await;
    release(data);
    pause().await;
}
async fn byte(clk: &mut Output<'static>, data: &mut Flex<'static>, mut value: u8) -> bool {
    for _ in 0..8 {
        clk.set_low();
        if value & 1 == 0 {
            low(data);
        } else {
            release(data);
        }
        pause().await;
        clk.set_high();
        pause().await;
        value >>= 1;
    }
    clk.set_low();
    release(data);
    pause().await;
    clk.set_high();
    pause().await;
    let ack = data.is_low();
    clk.set_low();
    ack
}
async fn command(clk: &mut Output<'static>, data: &mut Flex<'static>, value: u8) -> bool {
    start(clk, data).await;
    let ack = byte(clk, data, value).await;
    stop(clk, data).await;
    ack
}

#[embassy_executor::task]
pub async fn task(mut clk: Output<'static>, mut data: Flex<'static>) {
    data.set_pull(Pull::Up);
    release(&mut data);
    let mut previous_frame = None;
    let mut last_edge = 0;
    loop {
        #[cfg(feature = "wwvb-client")]
        let (indicator, zone) = (
            crate::wwvb_client::indicators(super::now_ns()),
            crate::wwvb_settings::zone(),
        );
        #[cfg(not(feature = "wwvb-client"))]
        let (indicator, zone) = super::SHARED.lock(|s| {
            let s = s.borrow();
            (Indicators::snapshot(&s.clock, super::now_ns()), s.timezone.zone)
        });
        let offset = if super::DISPLAY_LOCAL || cfg!(feature = "wwvb-client") {
            indicator
                .utc_seconds
                .and_then(|s| timezone::offset(zone, s))
                .map_or(0, |v| v.0)
        } else {
            0
        };
        let digits = indicator.digits(offset);
        if previous_frame != Some(digits) {
            let mut ok = command(&mut clk, &mut data, 0x40).await;
            start(&mut clk, &mut data).await;
            ok &= byte(&mut clk, &mut data, 0xc0).await;
            for d in digits {
                ok &= byte(&mut clk, &mut data, d).await;
            }
            stop(&mut clk, &mut data).await;
            ok &= command(&mut clk, &mut data, 0x88 | super::TM1637_BRIGHTNESS).await;
            let completed = super::now_ns();
            super::state(|s| {
                s.display_updates += 1;
                if !ok {
                    s.display_errors += 1;
                }
                if indicator.mode == Mode::Pps && last_edge != indicator.edge_ns {
                    s.display_pps_latency_us = completed.saturating_sub(indicator.edge_ns) / 1000;
                }
            });
            last_edge = indicator.edge_ns;
            // Retry a failed transfer on the bounded refresh path.
            previous_frame = if ok { Some(digits) } else { None };
        }
        let _ = with_timeout(Duration::from_millis(100), super::DISPLAY_WAKE.wait()).await;
    }
}
