// Exercise the actual firmware formatter, without linking any hardware drivers.
#[allow(dead_code)]
#[path = "../../firmware/src/status.rs"]
mod status;
use status::{health, BuildInfo, State, HEALTH_CAPACITY};
use std::{
    io::Write,
    process::{Command, Stdio},
};

fn validate(s: State, time: u64) -> String {
    let info = BuildInfo {
        version: "0.2.0",
        receiver: "L76K",
        hostname: "ntp1",
        rustc: "rustc 1.100.0 (test)",
    };
    let mut out = heapless::String::<HEALTH_CAPACITY>::new();
    health(s, time, info, &mut out).expect("complete health body fits HTTP buffer");
    let mut child = Command::new("python3")
        .args([
            "-c",
            r#"
import json,sys
from pathlib import Path
sys.path.insert(0,'../tools')
import health_schema
def unique(pairs):
 d={}
 for key,value in pairs:
  assert key not in d, 'Duplicate JSON key: '+key
  d[key]=value
 return d
d=json.load(sys.stdin,object_pairs_hook=unique)
assert d['firmware']=='0.2.0-rust-test'
assert isinstance(d['stratum'],int)
assert isinstance(d['uncertainty_ns'],int)
assert isinstance(d['rtc_qualified'],bool)
for ubx in (False,True):
 health_schema.validate(d,health_schema.required(Path('../../main.c').read_text(),ubx))
"#,
        ])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(out.as_bytes())
        .unwrap();
    assert!(
        child.wait().unwrap().success(),
        "valid JSON with typed status fields"
    );
    out.as_str().to_owned()
}

fn assert_json(body: &str, assertions: &str) {
    let program = format!("import json,sys\nd=json.load(sys.stdin)\n{assertions}");
    let mut child = Command::new("python3")
        .args(["-c", &program])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(body.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
}

#[test]
fn common_c_aliases_preserve_units_counters_and_monotonic_lookup_age() {
    let mut s = State::new();
    s.ntp_errors = 7;
    s.http_failures.request_timeout = 3;
    s.http_failures.response_io = 5;
    s.signal.rate.rejects = 17;
    s.signal.rate.last_reject = 2;
    s.signal.rate.uncertainty_ppm = 0.025;
    s.signal.rate.pico_period_ns = 1_000_000_100.;
    s.timezone.last_lookup_ns = Some(10_000_000_000);
    s.timezone.last_lookup_utc = Some(4_000_000_000); // age uses counter, not UTC
    let text = validate(s, 12_500_000_000);
    assert_json(
        &text,
        r#"
assert d['sntp_send_errors']==7
assert d['http_errors']==8 and d['http_request_timeouts']==3
assert d['http_response_io_errors']==5 and d['http_response_timeouts']==0
assert d['rtc_32k_reject_count']==17 and d['rtc_32k_reject_reason']==2
assert d['rtc_32k_frequency_uncertainty_ppm']==0.025
assert d['rtc_32k_pico_period_ns']==1000000100
assert abs(d['rtc_pico_frequency_ratio']-1.0000001)<1e-10
assert d['timezone_last_lookup_age_s']==2
assert d['pps_interval_ns']==1000000000
assert d['rtc_sqw_age_ms']==-1 and d['rtc_reject_reason']=='NONE'
assert d['timing_state']=='UNSYNC' and d['rtc_trust']=='MISSING'
assert d['rtc_sqw_rephase_count']==0 and d['rtc_aging_ppm_per_lsb']==0.1
assert d['ntp_root_delay_us']==0
"#,
    );
}

#[test]
fn coarse_calendar_does_not_advertise_a_precision_valid_uncertainty() {
    let mut s = State::new();
    s.rtc_present = true;
    s.rtc_osf = false;
    s.clock
        .rtc_calendar_sample(Some(1_790_000_000), 1_000_000_000);
    let text = validate(s, 1_500_000_000);
    assert_json(
        &text,
        r#"
assert d['timing_state']=='RTC_COARSE'
assert d['rtc_calendar_valid'] is True and d['time_valid'] is True
assert d['clock_uncertainty_valid'] is False
assert d['clock_uncertainty_us']>0 and d['sntp_refid']=='LOCL'
"#,
    );
}

#[test]
fn configured_services_and_disabled_aging_are_reported_with_real_values() {
    let mut s = State::new();
    s.display_enabled = false;
    s.http_enabled = false;
    s.http_port = 8080;
    s.ntp_request_limit = 0;
    s.aging_config = pico_time_core::aging::Config {
        enabled: false,
        invert: true,
        window_seconds: 3600,
        min_samples: 12,
        max_step: 1,
        ppm_per_lsb: 0.25,
        max_uncertainty_ppm: 0.01,
    };
    let text = validate(s, 1_000_000_000);
    assert_json(
        &text,
        r#"
assert d['tm1637_enabled'] is False and d['http_server_enabled'] is False
assert d['http_server_port']==8080 and d['ntp_requests_per_second']==0
assert d['rtc_aging_enabled'] is False and d['rtc_calibration_status']=='Disabled'
assert d['rtc_aging_invert'] is True and d['rtc_aging_ppm_per_lsb']==0.25
assert d['rtc_calibration_required_s']==3600 and d['rtc_aging_max_step']==1
assert d['rtc_aging_min_samples']==12 and d['rtc_aging_max_uncertainty_ppm']==0.01
"#,
    );
}

#[test]
fn cold_boot_and_locked_health_are_complete_json() {
    let mut s = State::new();
    assert!(validate(s, 0).contains("\"clock_state\":\"UNLOCKED\""));
    for i in 1..=120 {
        let p = i * 1_000_000_000;
        s.clock.pulse(p);
        assert!(s
            .clock
            .fix(1_790_000_000 + i as i64, p + 20_000_000, p + 100_000_000));
        s.clock.rtc_edge(p + 300_000_000);
    }
    assert!(validate(s, 120_500_000_000).contains("\"clock_state\":\"LOCKED\""));
    s.clock
        .rtc_calendar_sample(Some(1_790_000_122), 122_500_000_000);
    assert!(validate(s, 122_500_000_000).contains("\"clock_state\":\"HOLDOVER\""));
}

#[test]
fn large_counters_do_not_truncate_the_payload() {
    let mut s = State::new();
    s.usb_rx_bytes = u64::MAX;
    s.usb_reset_requests = u64::MAX;
    s.usb_reset_failures = u64::MAX;
    s.ntp_requests = u64::MAX;
    s.ntp_responses = u64::MAX;
    s.clock.pulses = u64::MAX;
    s.clock.fixes = u64::MAX;
    s.clock.rejected = u64::MAX;
    s.signal.reports = u64::MAX;
    s.rtc_aging = -128;
    s.rtc_temperature = -40.;
    s.rtc_conversion_failed = true;
    s.rtc_sqw_capture = pico_time_core::sqw_capture::Statistics {
        edges: u64::MAX,
        ambiguous: u64::MAX,
        overflows: u64::MAX,
        stale: u64::MAX,
        maximum_lag_ns: u64::MAX,
        last_edge_ns: u64::MAX,
    };
    s.uart = pico_time_core::serial::Statistics {
        bytes: u64::MAX,
        hardware_errors: u64::MAX,
        queue_overflows: u64::MAX,
        generation: u32::MAX,
        last_lag_ns: u64::MAX,
        maximum_lag_ns: u64::MAX,
        ..pico_time_core::serial::Statistics::new()
    };
    s.clock.message_phase.consecutive = 255;
    s.clock.message_phase.average_us = 180_000;
    s.clock.message_phase.samples = u32::MAX;
    s.ubx_pvt = Some(pico_time_core::ubx::NavPvt {
        satellites: 84,
        fix_type: 3,
        flags: 1,
        valid: 7,
        longitude_1e7: -937_199_000,
        latitude_1e7: 300_927_000,
        pdop_100: u16::MAX,
        height_msl_mm: i32::MAX,
        ground_speed_mm_s: i32::MAX,
        nano: i32::MIN,
        time_accuracy_ns: u32::MAX,
        ..Default::default()
    });
    s.ubx_sat.total = 84;
    s.ubx_sat.used = 60;
    s.ubx_tp = pico_time_core::ubx::TimTp {
        tow_ms: u32::MAX,
        tow_sub_ms: u32::MAX,
        q_err: i32::MIN,
        week: u16::MAX,
        flags: 255,
        ref_info: 255,
    };
    let out = validate(s, u64::MAX);
    assert!(out.ends_with('}'));
    assert!(out.contains("Paused / conversion fault"));
}

#[test]
fn l76k_gga_statistics_render_without_ubx_placeholders() {
    let mut s = State::new();
    s.gga = Some(pico_time_core::gnss::Gga {
        fix_quality: 1,
        satellites: 15,
        hdop: 0.6,
        altitude_m: -5.2,
        position_valid: true,
        lat_e7: 300_927_000,
        lon_e7: -937_199_000,
    });
    s.gga_updated_ns = 1_000_000_000;
    s.navigation.hdop = 0.6;
    let out = validate(s, 1_500_000_000);
    assert!(out.contains("\"satellites\":15"));
    assert!(out.contains("\"hdop\":0.60"));
    assert!(out.contains("\"pdop\":-1.00"));
    assert!(out.contains("\"altitude_m\":-5.200"));
    assert!(out.contains("\"gga_age_ms\":500"));
}

#[test]
fn nmea_constellation_and_dop_fields_keep_their_c_names_and_units() {
    let mut s = State::new();
    s.navigation.in_view = [12, 9, 8, 14, 2, 0];
    s.navigation.used = [5, 3, 2, 6, 0, 9];
    s.navigation.fix_type = [3, 2, 3, 3, 0, 3];
    s.navigation.pdop = 1.7;
    s.navigation.hdop = 0.8;
    s.navigation.vdop = 1.5;
    let out = validate(s, 1_500_000_000);
    for field in [
        "\"pdop\":1.70",
        "\"hdop\":0.80",
        "\"vdop\":1.50",
        "\"gsv_gps\":12",
        "\"gsv_qzss\":2",
        "\"gsa_fix_glo\":2",
        "\"nmea_used_gn\":9",
    ] {
        assert!(out.contains(field), "{field}");
    }
}

#[test]
fn timezone_and_display_settings_render_with_dst_and_range_status() {
    use pico_time_core::{
        timezone,
        timezone_policy::{Config, Mode, Policy},
    };
    let mut s = State::new();
    let zone = timezone::id_from_name("America/New_York").unwrap();
    s.timezone = Policy::new(Config {
        mode: Mode::Manual(zone),
        ..Config::DEFAULT
    })
    .view();
    s.display_local = false;
    s.display_brightness = 0;
    s.clock
        .rtc_calendar_sample(Some(1_772_953_200), 1_000_000_000);
    let out = validate(s, 1_000_000_000);
    for field in [
        "\"timezone\":\"America/New_York\"",
        "\"timezone_mode\":\"MANUAL\"",
        "\"timezone_source\":\"CONFIG\"",
        "\"timezone_offset_seconds\":-14400",
        "\"timezone_is_dst\":true",
        "\"display_time_mode\":\"UTC\"",
        "\"tm1637_brightness\":0",
        "\"local_time\":\"2026-03-08 03:00:00\"",
    ] {
        assert!(out.contains(field), "{field}");
    }
    s.clock
        .rtc_calendar_sample(Some(2_556_144_000), 2_000_000_000);
    assert!(validate(s, 2_000_000_000).contains("\"timezone_rules_out_of_range\":true"));
}

#[test]
fn navigation_position_does_not_require_trusted_utc_but_rejects_bad_ingress() {
    let mut s = State::new();
    assert!(s.clock.utc_ns(1_000_000_000).is_none());
    s.navigation_position(300_927_000, -937_199_000, 900_000_000, 1_000_000_000);
    let expected = s.position.unwrap();
    assert_eq!(expected.received_ns, 900_000_000);
    assert!(s.clock.utc_ns(1_000_000_000).is_none());
    for (lat, received, now) in [
        (900_000_001, 1_000_000_000, 1_000_001_000),
        (0, 1_000_000_000, 1_500_000_001),
        (0, 2_000_000_000, 1_000_000_000),
        (0, 800_000_000, 1_000_000_000),
    ] {
        s.navigation_position(lat, 0, received, now);
        assert_eq!(s.position.unwrap().received_ns, expected.received_ns);
        assert_eq!(s.position.unwrap().latitude_e7, expected.latitude_e7);
    }
}
