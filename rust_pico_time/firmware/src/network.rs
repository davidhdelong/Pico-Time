//! Wi-Fi, NTP, HTTP and health broadcasts belong exclusively to core 1.
use crate::{
    bridge, broadcast,
    mailbox::{Publisher, Subscriber},
    now_ns,
    status::{health, BuildInfo, State, HEALTH_CAPACITY},
    Irqs, HEALTH_BROADCAST_CRC, HEALTH_BROADCAST_ENABLE, HEALTH_BROADCAST_PORT, HTTP_SERVER_ENABLE,
    HTTP_SERVER_PORT, LED_WAKE, SNTP_MAX_REQUESTS_PER_SECOND, VARIANT, WIFI_HOSTNAME,
    WIFI_CONNECT_TIMEOUT_MS, WIFI_NO_POWERSAVE, WIFI_RETRY_MAX_MS,
    WIFI_RETRY_MIN_MS, WIFI_RSSI_ENABLE,
};
use core::cell::RefCell;
use core::fmt::Write as _;
use embassy_executor::Spawner;
use embassy_futures::select::{select3, Either3};
use embassy_net::{
    tcp::TcpSocket,
    udp::{PacketMetadata, UdpSocket},
    Stack, StackResources,
};
use embassy_rp::{
    dma,
    gpio::{Level, Output},
    peripherals::{DMA_CH0, PIN_23, PIN_24, PIN_25, PIN_29, PIO0},
    pio::Pio,
    Peri,
};
use embassy_sync::blocking_mutex::{raw::ThreadModeRawMutex, Mutex};
use embassy_time::{with_timeout, Duration, Instant, Timer};
use embedded_io_async::Write;
use pico_time_core::{
    indicators::{Indicators, Mode as IndicatorMode},
    ntp,
};
use static_cell::StaticCell;

pub struct Hardware {
    pub pio: Peri<'static, PIO0>,
    pub dma: Peri<'static, DMA_CH0>,
    pub power: Peri<'static, PIN_23>,
    pub cs: Peri<'static, PIN_25>,
    pub data: Peri<'static, PIN_24>,
    pub clock: Peri<'static, PIN_29>,
}
static LOCAL: Mutex<ThreadModeRawMutex, RefCell<Option<bridge::Network<'static>>>> =
    Mutex::new(RefCell::new(None));
fn local<R>(f: impl FnOnce(&mut bridge::Network<'static>) -> R) -> R {
    assert_eq!(
        embassy_rp::pac::SIO.cpuid().read(),
        1,
        "Networking belongs to core 1"
    );
    LOCAL.lock(|s| f(s.borrow_mut().as_mut().expect("network bridge initialized")))
}
fn update(f: impl FnOnce(&mut bridge::Counters)) {
    local(|s| s.update(f));
}
fn snapshot() -> State {
    local(|s| s.snapshot())
}

pub fn start(
    hw: Hardware,
    frames: Subscriber<'static, State>,
    reports: Publisher<'static, bridge::Counters>,
) -> ! {
    use embassy_rp::interrupt::{InterruptExt, Priority};
    assert_eq!(embassy_rp::pac::SIO.cpuid().read(), 1);
    // core1_setup enables GPIO IRQs by default; timing GPIO ownership stays on 0.
    embassy_rp::interrupt::IO_IRQ_BANK0.disable();
    embassy_rp::interrupt::DMA_IRQ_0.set_priority(Priority::P3);
    LOCAL.lock(|s| *s.borrow_mut() = Some(bridge::Network::new(frames, reports)));
    static EXECUTOR: StaticCell<embassy_rp::executor::Executor> = StaticCell::new();
    EXECUTOR
        .init(embassy_rp::executor::Executor::new())
        .run(|spawner| spawner.spawn(boot(hw, spawner).unwrap()));
}

async fn drive_led(control: &mut cyw43::Control<'static>, last: &mut Option<bool>) {
    let indicator = if cfg!(feature = "wwvb-client") {
        #[cfg(feature = "wwvb-client")]
        { crate::wwvb_client::indicators(now_ns()) }
        #[cfg(not(feature = "wwvb-client"))]
        unreachable!()
    } else {
        Indicators::snapshot(&snapshot().clock, now_ns())
    };
    if *last != Some(indicator.on) {
        control.gpio_set(0, indicator.on).await;
        let completed = now_ns();
        update(|s| {
            s.led_on = indicator.on;
            s.led_updates += 1;
            if indicator.mode == IndicatorMode::Pps {
                s.led_pps_latency_us = completed.saturating_sub(indicator.edge_ns) / 1000;
            }
        });
        *last = Some(indicator.on);
    }
}

async fn wait_wifi_retry(
    control: &mut cyw43::Control<'static>,
    last: &mut Option<bool>,
    delay_ms: u64,
) {
    let deadline = Instant::now() + Duration::from_millis(delay_ms);
    while Instant::now() < deadline {
        drive_led(control, last).await;
        let _ = with_timeout(Duration::from_millis(100), LED_WAKE.wait()).await;
    }
}

#[embassy_executor::task]
async fn cyw_runner(
    runner: cyw43::Runner<
        'static,
        cyw43::SpiBus<Output<'static>, cyw43_pio::PioSpi<'static, PIO0, 0>>,
    >,
) -> ! {
    runner.run().await
}

#[embassy_executor::task]
async fn net_runner(mut runner: embassy_net::Runner<'static, cyw43::NetDriver<'static>>) -> ! {
    runner.run().await
}

#[embassy_executor::task]
async fn network_heartbeat(stack: Stack<'static>) {
    loop {
        update(|s| {
            s.wifi_link = stack.is_link_up();
            s.ip_address = stack
                .config_v4()
                .map_or([0; 4], |c| c.address.address().octets());
            s.last_network_poll = now_ns();
        });
        Timer::after_millis(250).await;
    }
}

#[embassy_executor::task]
async fn ntp_task(stack: Stack<'static>) {
    let mut rx_meta = [PacketMetadata::EMPTY; 8];
    let mut tx_meta = [PacketMetadata::EMPTY; 2];
    let mut rx_buffer = [0; 4096];
    let mut tx_buffer = [0; 512];
    let mut socket = UdpSocket::new(
        stack,
        &mut rx_meta,
        &mut rx_buffer,
        &mut tx_meta,
        &mut tx_buffer,
    );
    socket.bind(123).unwrap();
    let mut input = [0; 48];
    let mut gate = ntp::RequestGate::new(SNTP_MAX_REQUESTS_PER_SECOND);
    loop {
        // Like C's pbuf_copy_partial, inspect only the fixed header while
        // accepting extension-bearing datagrams without copying their bodies.
        let (n, peer) = socket
            .recv_from_with(|packet, peer| {
                let n = packet.len().min(input.len());
                input[..n].copy_from_slice(&packet[..n]);
                (n, peer)
            })
            .await;
        let received = now_ns();
        match gate.admit(&input[..n], received) {
            ntp::Admission::Malformed => {
                update(|s| s.ntp_malformed += 1);
                continue;
            }
            ntp::Admission::Limited => {
                update(|s| s.ntp_limited += 1);
                continue;
            }
            ntp::Admission::Accepted => {
                update(|s| s.ntp_requests += 1);
            }
        }
        let clock = snapshot().clock;
        if let Some(response) = ntp::reply(&input[..n], &clock, received, now_ns()) {
            let result =
                with_timeout(Duration::from_millis(100), socket.send_to(&response, peer)).await;
            update(|s| {
                if matches!(result, Ok(Ok(()))) {
                    s.ntp_responses += 1;
                } else {
                    s.ntp_errors += 1;
                }
            });
        }
    }
}

#[embassy_executor::task]
async fn health_broadcast_task(stack: Stack<'static>) {
    let mut rx_meta = [];
    let mut rx_buffer = [];
    let mut tx_meta = [PacketMetadata::EMPTY; 1];
    let mut tx_buffer = [0; broadcast::CAPACITY];
    let mut socket = UdpSocket::new(
        stack,
        &mut rx_meta,
        &mut rx_buffer,
        &mut tx_meta,
        &mut tx_buffer,
    );
    if socket.bind(0).is_err() {
        update(|s| s.broadcast.send_errors = s.broadcast.send_errors.wrapping_add(1));
        return;
    }
    let mut schedule = pico_time_core::broadcast::Schedule::default();
    loop {
        let now = now_ns();
        let config = stack.config_v4();
        if let Some(nonce) = schedule.poll(now, stack.is_link_up() && config.is_some()) {
            if let Some(config) = config {
                let ip = config.address.address();
                let mut ip_text = heapless::String::<15>::new();
                if write!(ip_text, "{ip}").is_ok() {
                    let destination = pico_time_core::broadcast::directed_broadcast(
                        ip.octets(),
                        config.address.prefix_len(),
                    )
                    .unwrap_or([255; 4]);
                    let snapshot = snapshot();
                    let mut counters = snapshot.broadcast;
                    let mut out = heapless::String::<{ broadcast::CAPACITY }>::new();
                    let formatted = broadcast::packet::<{ broadcast::PREFIX_CAPACITY }>(
                        &snapshot,
                        now,
                        broadcast::Network {
                            host: WIFI_HOSTNAME,
                            ip: &ip_text,
                            link: true,
                        },
                        nonce,
                        HEALTH_BROADCAST_CRC,
                        &mut counters,
                        &mut out,
                    );
                    update(|s| s.broadcast.format_drops = counters.format_drops);
                    if formatted.is_ok() {
                        let endpoint = (
                            embassy_net::Ipv4Address::from(destination),
                            HEALTH_BROADCAST_PORT,
                        );
                        let sent = with_timeout(
                            Duration::from_millis(100),
                            socket.send_to(out.as_bytes(), endpoint),
                        )
                        .await;
                        update(|s| {
                            if matches!(sent, Ok(Ok(()))) {
                                s.broadcast.sent = s.broadcast.sent.saturating_add(1);
                            } else {
                                s.broadcast.send_errors = s.broadcast.send_errors.wrapping_add(1);
                            }
                        });
                    }
                }
            }
        }
        Timer::after_millis(100).await;
    }
}

async fn abort_http(socket: &mut TcpSocket<'_>) {
    socket.abort();
    // Give the network runner time to send the reset before Drop removes
    // the socket. Bound the wait so a broken link cannot tie up a listener.
    let _ = with_timeout(Duration::from_millis(100), socket.flush()).await;
}

#[embassy_executor::task(pool_size = 8)]
async fn http_task(stack: Stack<'static>) {
    let mut rx = [0; 1024];
    // An entire compressed dashboard fits in one send queue, leaving TCP free
    // to send multiple segments while acknowledgements come back.
    let mut tx = [0; 7168];
    loop {
        let mut socket = TcpSocket::new(stack, &mut rx, &mut tx);
        socket.set_timeout(Some(Duration::from_secs(5)));
        socket.set_nagle_enabled(false);
        if socket.accept(HTTP_SERVER_PORT).await.is_err() {
            update(|s| s.http_failures.accept += 1);
            continue;
        }
        #[cfg(feature = "wwvb-client")]
        let request = crate::wwvb_http::receive_client(&mut socket);
        #[cfg(not(feature = "wwvb-client"))]
        let request = crate::http_request::receive(&mut socket, cfg!(feature = "wwvb"));
        let request = match with_timeout(Duration::from_secs(3), request).await {
            Ok(Ok(Some(request))) => request,
            Ok(Ok(None)) => {
                socket.close();
                let _ = with_timeout(Duration::from_secs(1), socket.flush()).await;
                continue;
            }
            result => {
                update(|s| match result {
                    Err(_) => s.http_failures.request_timeout += 1,
                    _ => s.http_failures.request_io += 1,
                });
                abort_http(&mut socket).await;
                continue;
            }
        };
        #[cfg(feature = "wwvb-client")]
        let (route, settings_body) = request;
        #[cfg(not(feature = "wwvb-client"))]
        let route = request;
        update(|s| s.http_requests = s.http_requests.saturating_add(1));
        let snapshot = snapshot();
        let mut json = heapless::String::<HEALTH_CAPACITY>::new();
        use pico_time_core::http_request::Route;
        let (status, mime, body) = if route == Route::ClientSettings {
            #[cfg(feature = "wwvb-client")]
            if crate::wwvb_settings::settings().public(&mut json).is_ok() {
                ("200 OK", "text/plain; charset=utf-8", json.as_bytes())
            } else {
                ("500 Internal Server Error", "text/plain", b"Settings unavailable".as_slice())
            }
            #[cfg(not(feature = "wwvb-client"))]
            unreachable!()
        } else if route == Route::SaveClientSettings {
            #[cfg(feature = "wwvb-client")]
            if settings_body.as_slice() == b"RESET WWVB SETTINGS" {
                if crate::wwvb_settings::reset().await {
                    ("200 OK", "text/plain", b"EEPROM settings erased and verified. Defaults restored.".as_slice())
                } else {
                    ("503 Service Unavailable", "text/plain", b"Reset incomplete. WWVB was stopped. Retry the reset.".as_slice())
                }
            } else {
                match crate::wwvb_settings::save(&settings_body).await {
                    Some(true) => ("200 OK", "text/plain", b"Saved and verified in EEPROM. Wi-Fi changes may move the dashboard.".as_slice()),
                    Some(false) => ("503 Service Unavailable", "text/plain", b"EEPROM save could not be verified".as_slice()),
                    None => ("400 Bad Request", "text/plain", b"Invalid settings. Use an installed timezone, one to three distinct unicast IPv4 addresses, and valid Wi-Fi credentials.".as_slice()),
                }
            }
            #[cfg(not(feature = "wwvb-client"))]
            unreachable!()
        } else if route == Route::Health && cfg!(feature = "wwvb-client") {
            #[cfg(feature = "wwvb-client")]
            {
                let now = now_ns();
                let (source, utc) = crate::wwvb_client::time(now);
                let result = write!(json, "{{\"version\":\"{}\",\"clock_state\":\"{}\",\"unix\":",
                                    env!("CARGO_PKG_VERSION"), source.name())
                    .and_then(|()| match utc {
                        Some(utc) => write!(json, "{}", utc.div_euclid(pico_time_core::NS)),
                        None => json.push_str("null").map_err(|_| core::fmt::Error),
                    })
                    .and_then(|()| {
                        use pico_time_core::{civil, timezone, NS};
                        let zone = crate::wwvb_settings::zone();
                        write!(json, ",\"uptime_s\":{}", now / NS as u64)?;
                        write!(json, ",\"settings_saved\":{}", crate::wwvb_settings::has_saved_settings())?;
                        write!(json, ",\"timezone\":\"{}\",\"unix_ms\":", timezone::name(zone))?;
                        match utc {
                            Some(ns) => {
                                let unix = ns.div_euclid(NS);
                                let offset = timezone::offset(zone, unix).map_or(0, |(seconds, _)| seconds);
                                let (_, _, _, h, m, _) = civil(unix + i64::from(offset));
                                write!(json, "{},\"display_offset_seconds\":{offset},\"display_time\":\"{h:02}:{m:02}\"",
                                       ns.div_euclid(1_000_000))
                            }
                            None => json.push_str("null,\"display_offset_seconds\":null,\"display_time\":null")
                                .map_err(|_| core::fmt::Error),
                        }
                    })
                    .and_then(|()| {
                        let (sqw, clock32, qualified) = crate::wwvb_client::rtc_diagnostics(now_ns());
                        write!(json, ",\"rtc_input\":\"{}\",\"rtc_sqw_detected\":{sqw},\"rtc_reference_qualified\":{qualified},\"rtc_32khz_detected\":",
                            crate::wwvb_settings::rtc_input().name())?;
                        match clock32 {
                            Some(detected) => write!(json, "{detected}")?,
                            None => json.push_str("null").map_err(|_| core::fmt::Error)?,
                        }
                        let (model, filtered, server) = crate::wwvb_client::ntp_diagnostics();
                        if model.is_some() {
                            write!(json, ",\"ntp_server\":\"{server}\"")?;
                        } else {
                            json.push_str(",\"ntp_server\":null").map_err(|_| core::fmt::Error)?;
                        }
                        write!(json, ",\"ntp_filtered\":{filtered}")?;
                        if let Some(model) = model {
                            let age = now_ns().saturating_sub(model.last_valid_ns) / 1_000_000_000;
                            write!(json, ",\"ntp_samples\":{},\"ntp_age_s\":{age},\"ntp_delay_ms\":{:.3},\"ntp_phase_correction_ms\":{:.3},\"ntp_frequency_ppb\":",
                                   model.samples, model.delay_ns as f64 / 1e6, model.phase_ns as f64 / 1e6)?;
                            if model.rate_learned {
                                write!(json, "{}", model.rate_ppb)
                            } else {
                                json.push_str("null").map_err(|_| core::fmt::Error)
                            }
                        } else {
                            json.push_str(",\"ntp_samples\":0,\"ntp_age_s\":null,\"ntp_delay_ms\":null,\"ntp_phase_correction_ms\":null,\"ntp_frequency_ppb\":null")
                                .map_err(|_| core::fmt::Error)
                        }
                    })
                    .and_then(|()| crate::wwvb::append_health(&mut json));
                if result.is_ok() {
                    ("200 OK", "application/json", json.as_bytes())
                } else {
                    ("500 Internal Server Error", "text/plain", b"Status unavailable".as_slice())
                }
            }
            #[cfg(not(feature = "wwvb-client"))]
            unreachable!()
        } else if route == Route::Health {
            if health(
                snapshot,
                now_ns(),
                BuildInfo {
                    version: env!("CARGO_PKG_VERSION"),
                    receiver: VARIANT,
                    hostname: WIFI_HOSTNAME,
                    rustc: env!("PICO_RUSTC_VERSION"),
                },
                &mut json,
            )
            .and_then(|()| {
                let (trigger_enabled, trigger_ready) = crate::trigger_control::state();
                json.pop();
                let (gnss_mask, gnss_status) = crate::gnss_config::state();
                write!(json, ",\"pps_trigger_enabled\":{trigger_enabled},\"pps_trigger_ready\":{trigger_ready},\"gnss_configurable\":{},\"gnss_supported_mask\":{},\"gnss_saved_mask\":{gnss_mask},\"gnss_config_status\":\"{gnss_status}\"}}",
                    crate::GPS_CONFIGURE_MODULE, crate::gnss_config::SUPPORTED)?;
                #[cfg(feature = "l76k")]
                {
                    json.pop();
                    write!(json, ",\"rtc_type\":{}}}", crate::rtc_profile::current() as u8)?;
                }
                #[cfg(feature = "wwvb")]
                {
                    json.pop();
                    crate::wwvb::append_health(&mut json)?;
                }
                Ok(())
            })
            .is_err()
            {
                update(|s| s.http_failures.health_format += 1);
                json.clear();
                let _ = json.push_str("{\"error\":\"Health snapshot too large\"}");
                (
                    "500 Internal Server Error",
                    "application/json",
                    json.as_bytes(),
                )
            } else {
                ("200 OK", "application/json", json.as_bytes())
            }
        } else if route == Route::DashboardGzip {
            (
                "200 OK",
                "text/html; charset=utf-8",
                include_bytes!(concat!(env!("OUT_DIR"), "/dashboard.html.gz")).as_slice(),
            )
        } else if route == Route::Dashboard {
            (
                "200 OK",
                "text/html; charset=utf-8",
                include_bytes!(concat!(env!("OUT_DIR"), "/dashboard.html")).as_slice(),
            )
        } else if matches!(route, Route::RtcType(_) | Route::ResetL76kSettings) {
            #[cfg(feature = "l76k")]
            {
                use crate::rtc_profile::Request;
                use pico_time_core::wwvb_storage::RtcType;
                let command = match route {
                    Route::RtcType(value) => RtcType::from_byte(value).map(Request::Set),
                    Route::ResetL76kSettings => Some(Request::Reset),
                    _ => None,
                };
                match command {
                    Some(command) => {
                        if crate::rtc_profile::request(command).await {
                            let message = match command {
                                Request::Set(_) => b"RTC type saved and verified in EEPROM".as_slice(),
                                Request::Reset => b"EEPROM settings erased and verified. Rebooting.".as_slice(),
                            };
                            ("200 OK", "text/plain", message)
                        } else {
                            ("503 Service Unavailable", "text/plain", b"EEPROM operation incomplete or reset in progress".as_slice())
                        }
                    }
                    None => ("400 Bad Request", "text/plain", b"Invalid RTC type".as_slice()),
                }
            }
            #[cfg(not(feature = "l76k"))]
            ("404 Not Found", "text/plain", b"Not found".as_slice())
        } else if let Route::Constellations(mask) = route {
            use crate::gnss_config::Applied;
            let (status, message): (&str, &[u8]) = if cfg!(feature = "wwvb-client") || !crate::GPS_CONFIGURE_MODULE {
                ("404 Not Found", b"GNSS configuration disabled in this build\n")
            } else if !pico_time_core::constellation::valid(mask, cfg!(feature = "ubx")) {
                ("400 Bad Request", b"Unsupported GNSS selection\n")
            } else {
                match crate::gnss_config::save(mask).await {
                    Ok(Applied::Confirmed) => ("200 OK", b"Saved to EEPROM and confirmed by receiver\n"),
                    Ok(Applied::Sent) => ("200 OK", b"Saved to EEPROM and command sent to receiver\n"),
                    Ok(_) => ("502 Bad Gateway", b"Saved to EEPROM. Receiver change could not be confirmed.\n"),
                    Err(()) => ("503 Service Unavailable", b"EEPROM save could not be verified. Receiver setting unchanged.\n"),
                }
            };
            (status, "text/plain", message)
        } else if let Route::PpsTrigger(enabled) = route {
            if cfg!(feature = "wwvb-client") || crate::PPS_TRIGGER_GPIO < 0 {
                ("404 Not Found", "text/plain", b"PPS trigger unavailable\n".as_slice())
            } else if crate::trigger_control::save(enabled).await {
                ("200 OK", "text/plain", b"PPS trigger setting saved and verified\n".as_slice())
            } else {
                ("503 Service Unavailable", "text/plain", b"EEPROM save could not be verified\n".as_slice())
            }
        } else if let Route::Wwvb(_schedule) = route {
            #[cfg(feature = "wwvb")]
            {
                if crate::wwvb::save(_schedule).await {
                    (
                        "200 OK",
                        "text/plain",
                        b"Schedule saved and verified\n".as_slice(),
                    )
                } else {
                    (
                        "503 Service Unavailable",
                        "text/plain",
                        b"EEPROM schedule save could not be verified\n".as_slice(),
                    )
                }
            }
            #[cfg(not(feature = "wwvb"))]
            {
                ("404 Not Found", "text/plain", b"Not found\n".as_slice())
            }
        } else if route == Route::BadRequest {
            (
                "400 Bad Request",
                "text/plain",
                b"Invalid request\n".as_slice(),
            )
        } else {
            ("404 Not Found", "text/plain", b"Not found\n".as_slice())
        };
        let mut header = heapless::String::<256>::new();
        let encoding = match route {
            Route::DashboardGzip => "Vary: Accept-Encoding\r\nContent-Encoding: gzip\r\n",
            Route::Dashboard => "Vary: Accept-Encoding\r\n",
            _ => "",
        };
        let _ = write!(
            header,
            "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n{encoding}Cache-Control: no-store\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let result = with_timeout(Duration::from_secs(4), async {
            socket.write_all(header.as_bytes()).await?;
            socket.write_all(body).await?;
            // Queue FIN with the response. Embassy keeps queued bytes and
            // waits for both the data and FIN under this same deadline.
            socket.close();
            socket.flush().await
        })
        .await;
        match result {
            Ok(Ok(())) => {}
            Err(_) => {
                update(|s| s.http_failures.response_timeout += 1);
                abort_http(&mut socket).await;
            }
            Ok(Err(_)) => {
                update(|s| s.http_failures.response_io += 1);
                abort_http(&mut socket).await;
            }
        }
    }
}

#[embassy_executor::task]
async fn boot(hw: Hardware, spawner: Spawner) {
    let mut pio = Pio::new(hw.pio, Irqs);
    let spi = cyw43_pio::PioSpi::new(
        &mut pio.common,
        pio.sm0,
        cyw43_pio::DEFAULT_CLOCK_DIVIDER,
        pio.irq0,
        Output::new(hw.cs, Level::High),
        hw.data,
        hw.clock,
        dma::Channel::new(hw.dma, Irqs),
    );
    static RADIO: StaticCell<cyw43::State> = StaticCell::new();
    let (device, mut control, runner) = cyw43::new(
        RADIO.init(cyw43::State::new()),
        Output::new(hw.power, Level::Low),
        spi,
        cyw43::aligned_bytes!(concat!(env!("OUT_DIR"), "/43439A0.bin")),
        cyw43::aligned_bytes!(concat!(env!("OUT_DIR"), "/nvram_rp2040.bin")),
    )
    .await;
    spawner.spawn(cyw_runner(runner).unwrap());
    control
        .init(cyw43::aligned_bytes!(concat!(
            env!("OUT_DIR"),
            "/43439A0_clm.bin"
        )))
        .await;
    control
        .set_power_management(if WIFI_NO_POWERSAVE {
            cyw43::PowerManagementMode::None
        } else {
            cyw43::PowerManagementMode::PowerSave
        })
        .await;
    // Keep listeners available while earlier responses await ACK/FIN. DHCP,
    // NTP and eight HTTP workers leave two spare socket resource slots.
    static STACK: StaticCell<StackResources<12>> = StaticCell::new();
    let seed = embassy_rp::clocks::RoscRng.next_u64();
    let mut dhcp = embassy_net::DhcpConfig::default();
    dhcp.hostname = Some(WIFI_HOSTNAME.try_into().expect("validated DHCP hostname"));
    let (stack, runner) = embassy_net::new(
        device,
        embassy_net::Config::dhcpv4(dhcp),
        STACK.init(StackResources::new()),
        seed,
    );
    spawner.spawn(net_runner(runner).unwrap());
    spawner.spawn(network_heartbeat(stack).unwrap());
    if !cfg!(feature = "wwvb-client") {
        spawner.spawn(ntp_task(stack).unwrap());
    }
    #[cfg(feature = "wwvb-client")]
    spawner.spawn(crate::wwvb_client::ntp_task(stack).unwrap());
    if HTTP_SERVER_ENABLE {
        for _ in 0..8 {
            spawner.spawn(http_task(stack).unwrap());
        }
    }
    if HEALTH_BROADCAST_ENABLE && !cfg!(feature = "wwvb-client") {
        spawner.spawn(health_broadcast_task(stack).unwrap());
    }
    let mut last_led = None;
    let mut last_rssi = 0;
    let mut retry_ms = WIFI_RETRY_MIN_MS;
    #[cfg(feature = "wwvb-client")]
    let mut rejected_wifi = None;
    'join: loop {
        #[cfg(feature = "wwvb-client")]
        let desired_wifi = crate::wwvb_settings::wifi();
        #[cfg(feature = "wwvb-client")]
        let selected_wifi = if rejected_wifi.as_ref() == Some(&desired_wifi) {
            crate::wwvb_settings::default_wifi()
        } else {
            desired_wifi.clone()
        };
        #[cfg(feature = "wwvb-client")]
        let (ssid, password, auth_name) = (selected_wifi.ssid.as_str(), selected_wifi.password.as_str(), selected_wifi.auth);
        #[cfg(not(feature = "wwvb-client"))]
        let (ssid, password, auth_name) = (crate::WIFI_SSID, crate::WIFI_PASSWORD, crate::WIFI_AUTH_NAME);
        let auth = match auth_name {
            "OPEN" => cyw43::JoinAuth::Open,
            "WPA3" => cyw43::JoinAuth::Wpa3,
            "WPA2_WPA3" => cyw43::JoinAuth::Wpa2Wpa3,
            _ => cyw43::JoinAuth::Wpa2,
        };
        let mut options = if auth == cyw43::JoinAuth::Open {
            cyw43::JoinOptions::new_open()
        } else {
            cyw43::JoinOptions::new(password.as_bytes())
        };
        options.auth = auth;
        update(|s| s.wifi_join_attempts += 1);
        let joined = with_timeout(Duration::from_millis(WIFI_CONNECT_TIMEOUT_MS), async {
            control.join(ssid, options).await?;
            stack.wait_link_up().await;
            Ok::<(), cyw43::JoinError>(())
        })
        .await;
        if !matches!(joined, Ok(Ok(()))) {
            update(|s| {
                s.wifi_join_failures += 1;
                if joined.is_err() {
                    s.wifi_join_timeouts += 1;
                }
            });
            // The driver explicitly cancels outstanding IOCTLs/subscriptions
            // on drop. Disassociate before retrying an incomplete join.
            let _ = with_timeout(Duration::from_secs(2), control.leave()).await;
            #[cfg(feature = "wwvb-client")]
            if selected_wifi != crate::wwvb_settings::default_wifi() {
                rejected_wifi = Some(desired_wifi);
                continue;
            }
            wait_wifi_retry(&mut control, &mut last_led, retry_ms).await;
            retry_ms = retry_ms.saturating_mul(2).min(WIFI_RETRY_MAX_MS);
            continue 'join;
        }
        retry_ms = WIFI_RETRY_MIN_MS;
        update(|s| {
            s.wifi_joins += 1;
        });
        loop {
            drive_led(&mut control, &mut last_led).await;
            let now = now_ns();
            let last_pps = snapshot().clock.last_pps;
            if WIFI_RSSI_ENABLE
                && now.saturating_sub(last_rssi) >= 5_000_000_000
                && pico_time_core::broadcast::radio_diagnostics_window(now, last_pps)
            {
                last_rssi = now;
                if let Ok(rssi) = with_timeout(Duration::from_millis(20), control.get_rssi()).await
                {
                    update(|s| {
                        s.wifi_rssi = rssi;
                        s.wifi_rssi_updated_ns = now_ns();
                    });
                }
            }
            #[cfg(feature = "wwvb-client")]
            if crate::wwvb_settings::wifi() != desired_wifi {
                rejected_wifi = None;
                let _ = with_timeout(Duration::from_secs(2), control.leave()).await;
                continue 'join;
            }
            // PPS/SQW hardware events wake immediately; the timeout only
            // expires stale-source modes when the hardware stops producing edges.
            if matches!(
                select3(
                    stack.wait_link_down(),
                    LED_WAKE.wait(),
                    Timer::after_millis(100)
                )
                .await,
                Either3::First(())
            ) {
                break;
            }
        }
        wait_wifi_retry(&mut control, &mut last_led, WIFI_RETRY_MIN_MS).await;
    }
}
