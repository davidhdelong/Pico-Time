use std::{env, fs, path::PathBuf};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let rustc = std::process::Command::new(env::var_os("RUSTC").unwrap())
        .arg("--version")
        .output()
        .expect("read rustc version");
    assert!(rustc.status.success());
    let version = String::from_utf8(rustc.stdout).unwrap();
    println!("cargo:rustc-env=PICO_RUSTC_VERSION={}", version.trim());
    fs::write(out.join("memory.x"), include_bytes!("memory.x")).unwrap();
    for key in [
        "PICO_TIMEZONE_MODE",
        "PICO_TIMEZONE_MANUAL_NAME",
        "PICO_DISPLAY_TIME_MODE",
        "PICO_TIMEZONE_MOVE_THRESHOLD_KM",
        "PICO_TIMEZONE_CANDIDATE_COUNT",
        "PICO_TM1637_BRIGHTNESS",
        "PICO_HEALTH_BROADCAST_ENABLE",
        "PICO_HEALTH_BROADCAST_PORT",
        "PICO_HEALTH_BROADCAST_CRC",
        "PICO_WIFI_RSSI_ENABLE",
        "PICO_DEBUG_LOG",
        "PICO_WWVB_GPIO",
        "PICO_WWVB_EEPROM_ADDR",
        "PICO_GPS_PPS_PIN",
        "PICO_GPS_NMEA_TIME_OFFSET_SEC",
        "PICO_PPS_TRIGGER_GPIO",
        "PICO_PPS_PRESENT_TIMEOUT_US",
        "PICO_GPS_HOLDOVER_TIMEOUT_MS",
        "PICO_RTC_SQW_PRESENT_TIMEOUT_US",
        "PICO_GNSS_RECOVERY_GOOD_PULSES",
        "PICO_RTC_SQW_PIN",
        "PICO_RTC_32KHZ_GPIO",
        "PICO_TM1637_CLK_PIN",
        "PICO_TM1637_DIO_PIN",
        "PICO_TM1637_ENABLE",
        "PICO_HTTP_SERVER_ENABLE",
        "PICO_HTTP_SERVER_PORT",
        "PICO_SNTP_MAX_REQUESTS_PER_SECOND",
        "PICO_RTC_AGING_ENABLE",
        "PICO_RTC_AGING_INVERT",
        "PICO_RTC_AGING_WINDOW_SEC",
        "PICO_RTC_AGING_MIN_SAMPLES",
        "PICO_RTC_AGING_MAX_STEP",
        "PICO_RTC_AGING_PPM_PER_LSB",
        "PICO_RTC_AGING_MAX_UNCERTAINTY_PPM",
        "PICO_GPS_UART_ID",
        "PICO_GPS_UART_TX_PIN",
        "PICO_GPS_UART_RX_PIN",
        "PICO_GPS_CONFIGURE_MODULE",
        "PICO_GPS_UART_BOOT_BAUD",
        "PICO_GPS_UART_BAUD",
        "PICO_RTC_I2C_ID",
        "PICO_RTC_SDA_PIN",
        "PICO_RTC_SCL_PIN",
        "PICO_RTC_I2C_BAUD",
        "PICO_PPS_AB_ALPHA_SHIFT",
        "PICO_PPS_AB_BETA_SHIFT",
        "PICO_PPS_MEDIAN_WINDOW",
        "PICO_PPS_OUTLIER_FLOOR_NS",
        "PICO_RMC_PPS_MAX_OFFSET_US",
        "PICO_RMC_PPS_MIN_OFFSET_US",
        "PICO_RMC_PPS_MARGIN_US",
        "PICO_RMC_PPS_STD_MULT",
        "PICO_RMC_PPS_EMA_SHIFT",
        "PICO_RMC_PPS_MIN_CONSISTENT",
        "PICO_RMC_PPS_BOOTSTRAP_SAMPLES",
        "PICO_RMC_PPS_BOOTSTRAP_MAX_OFFSET_US",
        "PICO_ACCURACY_RMC_MAX_WINDOW_US",
        "PICO_ACCURACY_RMC_RMS_MULT",
        "PICO_ACCURACY_RMC_RMS_MARGIN_US",
        "PICO_RTC_HOLDOVER_MAX_DURATION_S",
        "PICO_RTC_HOLDOVER_MAX_ERROR_NS",
        "PICO_RTC_HOLDOVER_MARGIN_NS",
        "PICO_RTC_SYNC_INTERVAL_MS",
        "PICO_RTC_SYNC_EXTENDED_MS",
        "PICO_RTC_SYNC_FORCE_SET_SEC",
        "PICO_WIFI_CONNECT_TIMEOUT_MS",
        "PICO_WIFI_RETRY_MIN_MS",
        "PICO_WIFI_RETRY_MAX_MS",
        "PICO_WATCHDOG_TIMEOUT_MS",
        "PICO_WIFI_AUTH",
        "PICO_WIFI_NO_POWERSAVE",
    ] {
        println!("cargo:rerun-if-env-changed={key}");
    }
    println!("cargo:rerun-if-changed=../tools/presentation_config.py");
    println!("cargo:rerun-if-changed=../tools/runtime_config.py");
    println!("cargo:rerun-if-changed=../tools/hardware_config.py");
    println!("cargo:rerun-if-changed=../../generated/timezone_data.c");
    let client = env::var_os("CARGO_FEATURE_WWVB_CLIENT").is_some();
    let mut presentation = std::process::Command::new("python3");
    presentation.args(["../tools/presentation_config.py", "../../generated/timezone_data.c"])
        .arg(out.join("presentation.rs"));
    if client && env::var("PICO_TIMEZONE_MODE").map_or(true, |mode| mode.eq_ignore_ascii_case("AUTO")) {
        presentation.env("PICO_TIMEZONE_MODE", "UTC");
    }
    assert!(presentation.status().expect("generate presentation build settings").success(),
            "invalid presentation build configuration");
    if client {
        println!("cargo:rerun-if-env-changed=PICO_WWVB_NTP_SERVER");
        let server: std::net::Ipv4Addr = env::var("PICO_WWVB_NTP_SERVER")
            .unwrap_or_else(|_| "10.251.0.11".into()).parse().expect("PICO_WWVB_NTP_SERVER must be an IPv4 address");
        assert!(!server.is_unspecified() && !server.is_multicast() && !server.is_broadcast(),
                "PICO_WWVB_NTP_SERVER must be unicast");
        fs::write(out.join("ntp_server.rs"), format!("{:?}", server.octets())).unwrap();
        println!("cargo:rerun-if-changed=wwvb_client.html");
    }
    println!("cargo:rerun-if-changed=../tools/export_dashboard.py");
    println!("cargo:rerun-if-changed=../../main.c");
    let variant = if client {
        "wwvb-client"
    } else if env::var_os("CARGO_FEATURE_UBX").is_some() {
        "ubx"
    } else {
        "l76k"
    };
    let mut dashboard_command = std::process::Command::new("python3");
    dashboard_command
        .args(["../tools/export_dashboard.py", "../../main.c", variant])
        .arg(out.join("dashboard.html"));
    if env::var_os("CARGO_FEATURE_WWVB").is_some() {
        dashboard_command.args(["--wwvb", "--holdover-ui"]);
    }
    dashboard_command.arg("--trigger-ui");
    if variant == "l76k" {
        dashboard_command.arg("--rtc-profile-ui");
    }
    let dashboard = dashboard_command.status().expect("export C dashboard");
    assert!(dashboard.success(), "dashboard extraction failed");
    println!("cargo:rustc-link-search={}", out.display());
    println!("cargo:rustc-link-arg-bins=--nmagic");
    println!("cargo:rustc-link-arg-bins=-Tlink.x");
    println!("cargo:rustc-link-arg-bins=--wrap=IO_IRQ_BANK0");
    println!("cargo:rerun-if-changed=memory.x");
    for key in ["PICO_WIFI_SSID", "PICO_WIFI_PASSWORD", "PICO_CYW43_ASSETS"] {
        println!("cargo:rerun-if-env-changed={key}");
    }
    let ssid = env::var("PICO_WIFI_SSID").expect("Set PICO_WIFI_SSID (see README)");
    let pass = if env::var("PICO_WIFI_AUTH").as_deref() == Ok("OPEN") {
        String::new()
    } else {
        env::var("PICO_WIFI_PASSWORD").expect("Set PICO_WIFI_PASSWORD (see README)")
    };
    println!("cargo:rerun-if-env-changed=PICO_WIFI_HOSTNAME");
    let hostname = env::var("PICO_WIFI_HOSTNAME").unwrap_or_else(|_| if client { "pico-wwvb".into() } else { "ntp1".into() });
    assert!(
        !hostname.is_empty()
            && hostname.len() <= 32
            && hostname
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
        "invalid Wi-Fi hostname"
    );
    assert!(
        !ssid.is_empty() && ssid.len() <= 32 && pass.len() <= 64,
        "invalid Wi-Fi settings"
    );
    fs::write(
        out.join("wifi.rs"),
        format!("const WIFI_SSID: &str = {ssid:?};\nconst WIFI_PASSWORD: &str = {pass:?};\nconst WIFI_HOSTNAME: &str = {hostname:?};\n"),
    )
    .unwrap();
    let assets = PathBuf::from(
        env::var_os("PICO_CYW43_ASSETS")
            .expect("Run tools/build.py to obtain licensed CYW43 firmware"),
    );
    for name in ["43439A0.bin", "43439A0_clm.bin", "nvram_rp2040.bin"] {
        fs::copy(assets.join(name), out.join(name)).expect("missing CYW43 asset");
    }
}
