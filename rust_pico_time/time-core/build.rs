use std::{env, path::PathBuf, process::Command};

fn main() {
    // Original C code is linked only into native host regression executables.
    // The ARM firmware path skips this branch and remains entirely Rust.
    if env::var("HOST").unwrap() == env::var("TARGET").unwrap() {
        let servo = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("servo_reference.c");
        let status = Command::new("python3")
            .args(["../tools/export_servo_reference.py", "../../main.c"])
            .arg(&servo)
            .status()
            .expect("extract C reference servo");
        assert!(status.success(), "C reference extraction failed");
        let phase = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("phase_reference.c");
        let status = Command::new("python3")
            .args(["../tools/export_phase_reference.py", "../../main.c"])
            .arg(&phase)
            .status()
            .expect("extract C message-phase reference");
        assert!(
            status.success(),
            "C message-phase reference extraction failed"
        );
        let navigation =
            PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("navigation_reference.c");
        let status = Command::new("python3")
            .args(["../tools/export_navigation_reference.py", "../../main.c"])
            .arg(&navigation)
            .status()
            .expect("extract C navigation reference");
        assert!(status.success(), "C navigation extraction failed");
        let broadcast =
            PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("broadcast_reference.c");
        let status = Command::new("python3")
            .args(["../tools/export_broadcast_reference.py", "../../main.c"])
            .arg(&broadcast)
            .status()
            .expect("extract C broadcast reference");
        assert!(status.success(), "C broadcast extraction failed");
        let capture = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("capture_reference.c");
        let status = Command::new("python3")
            .args(["../tools/export_capture_reference.py", "../../main.c"])
            .arg(&capture)
            .status()
            .expect("extract C capture reference");
        assert!(status.success(), "C capture extraction failed");
        let http = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("http_reference.c");
        let status = Command::new("python3")
            .args(["../tools/export_http_reference.py", "../../main.c"])
            .arg(&http)
            .status()
            .expect("extract C HTTP receive reference");
        assert!(status.success(), "C HTTP extraction failed");
        cc::Build::new()
            .file(http)
            .file(capture)
            .file(broadcast)
            .file(navigation)
            .file(servo)
            .file(phase)
            .file("../../ubx.c")
            .file("../../esp32_p4_ntp/main/p4_regression.c")
            .file("../../rtc_holdover.c")
            .file("../../ntp_uncertainty.c")
            .file("../../rtc_32k.c")
            .define("RTC_32K_HOST_TEST", "1")
            .define("RTC_32KHZ_GPIO", "22")
            .include("../..")
            .std("c11")
            .warnings(true)
            .extra_warnings(true)
            .warnings_into_errors(true)
            .compile("rtc_reference");
        if env::var("CARGO_CFG_TARGET_FAMILY").is_ok_and(|v| v == "unix") {
            println!("cargo:rustc-link-lib=m");
        }
        println!("cargo:rerun-if-changed=../../rtc_holdover.c");
        println!("cargo:rerun-if-changed=../../rtc_holdover.h");
        println!("cargo:rerun-if-changed=../../ntp_uncertainty.c");
        println!("cargo:rerun-if-changed=../../ntp_uncertainty.h");
        println!("cargo:rerun-if-changed=../../rtc_32k.c");
        println!("cargo:rerun-if-changed=../../rtc_32k.h");
        println!("cargo:rerun-if-changed=../../main.c");
        println!("cargo:rerun-if-changed=../../ubx.c");
        println!("cargo:rerun-if-changed=../../esp32_p4_ntp/main/p4_regression.c");
        println!("cargo:rerun-if-changed=../../esp32_p4_ntp/main/p4_regression.h");
        println!("cargo:rerun-if-changed=../../ubx.h");
        println!("cargo:rerun-if-changed=../../gps_validation.h");
        println!("cargo:rerun-if-changed=../tools/export_servo_reference.py");
        println!("cargo:rerun-if-changed=../tools/export_phase_reference.py");
        println!("cargo:rerun-if-changed=../tools/export_navigation_reference.py");
        println!("cargo:rerun-if-changed=../tools/export_broadcast_reference.py");
        println!("cargo:rerun-if-changed=../tools/export_capture_reference.py");
        println!("cargo:rerun-if-changed=../tools/export_http_reference.py");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("timezone.rs");
    let status = Command::new("python3")
        .args([
            "../tools/export_timezone.py",
            "../../generated/timezone_data.c",
            "../../generated/timezone_data.h",
        ])
        .arg(out)
        .status()
        .expect("Python 3 is required for the offline timezone export");
    assert!(status.success(), "timezone export failed");
    for path in [
        "../../generated/timezone_data.c",
        "../../generated/timezone_data.h",
        "../tools/export_timezone.py",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
}
