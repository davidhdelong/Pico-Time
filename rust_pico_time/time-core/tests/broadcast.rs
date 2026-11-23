#[allow(dead_code)]
#[path = "../../firmware/src/broadcast.rs"]
mod payload;
#[allow(dead_code)]
#[path = "../../firmware/src/status.rs"]
mod status;
use pico_time_core::{
    broadcast::{self, Counters, Schedule},
    gnss::Gga,
};
use status::State;
use std::{
    ffi::{c_char, CStr, CString},
    io::Write,
    process::{Command, Stdio},
};
unsafe extern "C" {
    fn broadcast_crc_reference(bytes: *const u8, length: usize) -> u32;
    fn broadcast_full_format_reference() -> *const c_char;
    fn broadcast_compact_reference(
        out: *mut c_char,
        capacity: usize,
        host: *const c_char,
        source: *const c_char,
        clock: *const c_char,
        quality: *const c_char,
        refid: *const c_char,
        values: *const i64,
    ) -> i32;
}
fn python(input: &str, code: &str) {
    let mut child = Command::new("python3")
        .args(["-c", code])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
}
fn packet(s: &State, now: u64, crc: bool, counters: &mut Counters) -> String {
    let mut out = heapless::String::<{ payload::CAPACITY }>::new();
    payload::packet::<{ payload::PREFIX_CAPACITY }>(
        s,
        now,
        payload::Network {
            host: "ntp1",
            ip: "10.254.0.10",
            link: true,
        },
        42,
        crc,
        counters,
        &mut out,
    )
    .unwrap();
    out.as_str().to_owned()
}

#[test]
fn crc_matches_actual_c_and_independent_ieee_vectors() {
    assert_eq!(broadcast::crc32_ieee(b"123456789"), 0xcbf4_3926);
    assert_eq!(broadcast::crc32_ieee(b""), 0);
    let mut data = [0; 4096];
    let mut seed = 0x19a7_b362u32;
    for n in 0..data.len() {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        data[n] = (seed >> 24) as u8;
        assert_eq!(broadcast::crc32_ieee(&data[..=n]), unsafe {
            broadcast_crc_reference(data.as_ptr(), n + 1)
        });
    }
}

#[test]
fn framing_crc_covers_only_the_open_prefix_and_failure_is_explicit() {
    let prefix = "{\"host\":\"ntp1\",\"nonce\":1";
    let mut out = heapless::String::<128>::new();
    broadcast::finish(prefix, true, &mut out).unwrap();
    python(&out,"import json,sys,zlib; s=sys.stdin.read();d=json.loads(s);prefix=s[:s.rfind(',\"crc\":')];assert d['crc']==format(zlib.crc32(prefix.encode()),'08X')");
    broadcast::finish(prefix, false, &mut out).unwrap();
    assert_eq!(out.as_str(), format!("{prefix}}}"));
    let mut tiny = heapless::String::<8>::new();
    assert!(broadcast::finish(prefix, true, &mut tiny).is_err());
}

#[test]
fn schedule_suppresses_offline_and_catch_up_bursts() {
    let mut schedule = Schedule::default();
    assert_eq!(schedule.poll(999_999_999, true), None);
    assert_eq!(schedule.poll(1_000_000_000, true), Some(1));
    assert_eq!(schedule.poll(1_500_000_000, true), None);
    assert_eq!(schedule.poll(2_000_000_000, false), None);
    assert_eq!(schedule.poll(20_000_000_000, false), None);
    assert_eq!(schedule.poll(20_000_000_001, true), Some(2));
    assert_eq!(schedule.poll(20_000_000_001, true), None);
    assert_eq!(schedule.poll(19_000_000_000, true), None);
    assert_eq!(schedule.poll(21_000_000_001, true), Some(3));
}

#[test]
fn subnet_broadcast_matches_ip_or_inverted_mask_including_host_routes() {
    for (ip, prefix, want) in [
        ([10, 254, 0, 10], 24, [10, 254, 0, 255]),
        ([10, 254, 9, 10], 16, [10, 254, 255, 255]),
        ([192, 168, 4, 70], 26, [192, 168, 4, 127]),
        ([10, 0, 0, 1], 0, [255; 4]),
        ([10, 0, 0, 1], 32, [10, 0, 0, 1]),
    ] {
        assert_eq!(broadcast::directed_broadcast(ip, prefix), Some(want));
    }
    assert_eq!(broadcast::directed_broadcast([10, 0, 0, 1], 33), None);
}

#[test]
fn optional_radio_query_yields_near_an_expected_pps_led_transition() {
    let pps = 10_000_000_000;
    for delay in [
        0,
        1_000_000,
        199_999_999,
        700_000_000,
        999_999_999,
        1_499_999_999,
    ] {
        assert!(!broadcast::radio_diagnostics_window(pps + delay, pps));
    }
    for delay in [200_000_000, 500_000_000, 699_999_999, 1_500_000_000] {
        assert!(broadcast::radio_diagnostics_window(pps + delay, pps));
    }
    assert!(!broadcast::radio_diagnostics_window(pps - 1000, pps));
    assert!(broadcast::radio_diagnostics_window(pps, 0));
}

#[test]
fn full_payload_has_exact_c_field_set_and_native_measurement_units() {
    let mut s = State::new();
    s.wifi_rssi = -61;
    s.pps_dma_overruns = 3;
    s.gga = Some(Gga {
        fix_quality: 1,
        satellites: 12,
        hdop: 0.8,
        altitude_m: 4.5,
        position_valid: true,
        lat_e7: 300_927_000,
        lon_e7: -937_199_000,
    });
    s.navigation.hdop = 0.8;
    s.navigation.pdop = 1.2;
    s.navigation.vdop = 1.7;
    s.navigation_position(300_927_000, -937_199_000, 120_000_000_000, 120_100_000_000);
    for n in 1..=120 {
        let edge = n * 1_000_000_000;
        s.clock.pulse(edge);
        assert!(s.clock.fix(
            1_790_000_000 + n as i64,
            edge + 20_000_000,
            edge + 100_000_000
        ));
    }
    let text = packet(&s, 120_500_000_000, false, &mut Counters::new());
    let format = unsafe { CStr::from_ptr(broadcast_full_format_reference()) }
        .to_str()
        .unwrap();
    python(
        &format!("{format}\n{text}"),
        r#"import json,re,sys
fmt,raw=sys.stdin.read().split('\n',1);d=json.loads(raw)
assert set(d)==set(re.findall(r'"([^"\\]+)":',fmt)),(set(d),fmt)
assert d['host']=='ntp1' and d['ip']=='10.254.0.10' and d['wifi_rssi']==-61
assert d['clock_state']=='LOCKED' and d['sntp_stratum']==1 and d['sntp_refid']=='GPS '
assert d['synced'] is True and d['nonce']==42 and d['rmc_age_ms']==400
assert d['fix'] is True and d['sats']==12 and d['hdop']==0.8 and d['alt_m']==4.5
assert abs(d['lat']-30.0927)<0.000003 and abs(d['lon']+93.7199)<0.000005
assert d['pps_age_ms']==500 and d['pll_us']==1000000 and d['pps_dma_overruns']==3
assert 'health_compact' not in d
"#,
    );
}

#[test]
fn oversized_full_payload_falls_back_to_the_actual_c_compact_format() {
    let mut s = State::new();
    s.gps_line_drops = u32::MAX;
    let mut counters = Counters {
        format_drops: 7,
        allocation_failures: 9,
        send_errors: 10,
        rtc_busy: 11,
        sent: 0,
    };
    // Inject a smaller fixed buffer into the same production formatter to
    // exercise its actual overflow/fallback branch with ordinary input data.
    let mut out = heapless::String::<{ payload::CAPACITY }>::new();
    payload::packet::<768>(
        &s,
        90_000_000_000,
        payload::Network {
            host: "ntp1",
            ip: "10.254.0.10",
            link: true,
        },
        42,
        true,
        &mut counters,
        &mut out,
    )
    .unwrap();
    let text = out.as_str().to_owned();
    assert!(
        text.contains("\"health_compact\":true"),
        "{} bytes: {text}",
        text.len()
    );
    assert_eq!(counters.format_drops, 8);
    let values = [
        0,
        0,
        0,
        0,
        0,
        1_000_000,
        16,
        u32::MAX as i64,
        -1,
        0,
        42,
        8,
        9,
        10,
        11,
    ];
    let strings = ["ntp1", "GPS", "UNLOCKED", "NONE", "LOCL"].map(|s| CString::new(s).unwrap());
    let mut buffer = [0u8; 2200];
    let n = unsafe {
        broadcast_compact_reference(
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            strings[0].as_ptr(),
            strings[1].as_ptr(),
            strings[2].as_ptr(),
            strings[3].as_ptr(),
            strings[4].as_ptr(),
            values.as_ptr(),
        )
    };
    assert!(n > 0);
    let prefix = std::str::from_utf8(&buffer[..n as usize]).unwrap();
    let crc = unsafe { broadcast_crc_reference(buffer.as_ptr(), n as usize) };
    assert_eq!(text, format!("{prefix},\"crc\":\"{crc:08X}\"}}"));
    // Exercise the real compact overflow path without leaving a stale frame.
    assert!(payload::packet::<32>(
        &s,
        90_000_000_000,
        payload::Network {
            host: "ntp1",
            ip: "10.254.0.10",
            link: true
        },
        43,
        true,
        &mut counters,
        &mut out
    )
    .is_err());
    assert!(out.is_empty());
    assert_eq!(counters.format_drops, 9);
}

#[test]
fn coarse_and_missing_time_never_advertise_synchronized_precision() {
    let mut s = State::new();
    s.clock
        .rtc_calendar_sample(Some(1_790_000_000), 1_000_000_000);
    let text = packet(&s, 1_100_000_000, false, &mut Counters::new());
    python(&text,"import json,sys;d=json.load(sys.stdin);assert d['sntp_quality']=='RTC_COARSE';assert d['sntp_stratum']==16;assert d['synced'] is False;assert d['src']=='RTC';assert d['unix']==1790000000;assert d['rtc_offset_s']==-1;assert d['rtc_offset_us']==-1");
    let text = packet(&State::new(), 1_100_000_000, false, &mut Counters::new());
    python(&text,"import json,sys;d=json.load(sys.stdin);assert d['unix']==0;assert d['sntp_stratum']==16;assert d['synced'] is False;assert d['sntp_refid']=='LOCL'");
}
