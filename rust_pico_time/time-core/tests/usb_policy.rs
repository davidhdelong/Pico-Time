use pico_time_core::usb_policy::{self, Reset};

#[test]
fn magic_baud_is_only_a_well_formed_cdc_out_request_on_the_control_interface() {
    let line = [0xb0, 4, 0, 0, 0, 0, 8];
    let expected = Some(Reset::Bootsel {
        disable: 0,
        gpio: None,
        active_low: false,
    });
    assert_eq!(usb_policy::decode(0x21, 0x20, 0, 0, 7, &line), expected);
    for bm in 0..=255 {
        if bm != 0x21 {
            assert_eq!(usb_policy::decode(bm, 0x20, 0, 0, 7, &line), None);
        }
    }
    for index in [1, 2, 0x100] {
        assert_eq!(usb_policy::decode(0x21, 0x20, 0, index, 7, &line), None);
    }
    for n in 0..7 {
        assert_eq!(
            usb_policy::decode(0x21, 0x20, 0, 0, n as u16, &line[..n]),
            None
        );
    }
    for rate in [0u32, 9600, 38400, 115200, u32::MAX] {
        let mut data = line;
        data[..4].copy_from_slice(&rate.to_le_bytes());
        assert_eq!(usb_policy::decode(0x21, 0x20, 0, 0, 7, &data), None);
    }
}

#[test]
fn reset_requests_do_not_confuse_msos_descriptor_reads_or_other_interfaces() {
    assert_eq!(
        usb_policy::decode(0x41, 2, 0, 2, 0, &[]),
        Some(Reset::Flash)
    );
    for bm in 0..=255 {
        if bm != 0x41 {
            assert_eq!(usb_policy::decode(bm, 1, 0, 2, 0, &[]), None);
        }
    }
    assert_eq!(usb_policy::decode(0xc0, 1, 0, 7, 256, &[]), None);
    for request in [0, 3, 0x20, 0xff] {
        assert_eq!(usb_policy::decode(0x41, request, 0, 2, 0, &[]), None);
    }
    assert_eq!(usb_policy::decode(0x41, 1, 0, 2, 1, &[0]), None);
    assert_eq!(usb_policy::decode(0x41, 1, 0, 0x102, 0, &[]), None);
}

#[test]
fn rom_plans_preserve_disabled_interfaces_gpio_polarity_and_a2_workaround() {
    let plan = usb_policy::decode(0x41, 1, 3 | 0x100 | 0x80 | (25 << 9), 2, 0, &[])
        .unwrap()
        .plan(3);
    assert_eq!(
        (plan.flags, plan.delay_ms, plan.p0, plan.p1),
        (0x102, 10, 0x33, 25)
    );
    let a2 = Reset::Bootsel {
        disable: 3,
        gpio: Some(25),
        active_low: true,
    }
    .plan(2);
    assert_eq!(a2.flags, 0x122);
    assert_eq!(
        Reset::Bootsel {
            disable: 0,
            gpio: None,
            active_low: false
        }
        .plan(2)
        .flags,
        0x102
    );
    let flash = Reset::Flash.plan(2);
    assert_eq!(
        (flash.flags, flash.delay_ms, flash.p0, flash.p1),
        (0x100, 100, 0, 0)
    );
}

#[test]
fn rp2350_serial_matches_the_sdk_and_bootrom_byte_order() {
    assert_eq!(
        usb_policy::serial([1, 0, 0xa454_a436, 0x44e1_5817])
            .unwrap()
            .as_str(),
        "44E15817A454A436"
    );
    assert_eq!(
        usb_policy::serial([1, 0, 0x0123_4567, 0x0000_00ab])
            .unwrap()
            .as_str(),
        "000000AB01234567"
    );
    assert!(usb_policy::serial([0, 0, 1, 2]).is_none());
}

#[test]
fn all_vendor_bootsel_values_match_the_actual_installed_sdk_callback() {
    use std::{path::PathBuf, process::Command};
    let sdk = std::env::var_os("PICO_SDK_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/opt/pico-sdk"));
    if !sdk
        .join("src/rp2_common/pico_usb_reset/usb_reset.c")
        .exists()
    {
        eprintln!("SDK reference comparison unavailable; pure protocol tests still run");
        return;
    }
    let directory = std::env::temp_dir().join(format!("pico-usb-reference-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let source = directory.join("reference.c");
    let executable = directory.join("reference");
    assert!(Command::new("python3")
        .arg("../tools/export_usb_sdk_reference.py")
        .arg(&sdk)
        .arg(&source)
        .status()
        .unwrap()
        .success());
    assert!(Command::new("cc")
        .args(["-std=c11", "-Wall", "-Wextra", "-Werror"])
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .status()
        .unwrap()
        .success());
    let output = Command::new(&executable).output().unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout.len(), 65536 * 12);
    for value in 0..=u16::MAX {
        let bytes = &output.stdout[value as usize * 12..][..12];
        let c: Vec<u32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        let plan = usb_policy::decode(0x41, 1, value, 2, 0, &[])
            .unwrap()
            .plan(3);
        let flags = (value as u32 & 3)
            | if c[0] != u32::MAX {
                0x20 | if c[2] != 0 { 0x10 } else { 0 }
            } else {
                0
            };
        assert_eq!((plan.p0, plan.p1), (flags, c[0]), "value {value:#06x}");
        assert_eq!(c[1], value as u32 & 3);
    }
    std::fs::remove_dir_all(directory).unwrap();
}
