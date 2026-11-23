#[allow(dead_code)]
#[path = "../../firmware/src/status.rs"]
mod status;
use status::{BuildInfo, State, HEALTH_CAPACITY};
use std::{
    io::Write,
    process::{Command, Stdio},
};

fn check(s: State, now: u64, ubx: bool, expected: &str, offline: bool) {
    let mut out = heapless::String::<HEALTH_CAPACITY>::new();
    status::health(
        s,
        now,
        BuildInfo {
            version: "0.2.13",
            receiver: if ubx { "UBX" } else { "L76K" },
            hostname: "ntp1",
            rustc: "rustc test",
        },
        &mut out,
    )
    .unwrap();
    let code = r#"
import importlib.util,json,re,subprocess,sys
from pathlib import Path
root=Path('../..')
spec=importlib.util.spec_from_file_location('export',root/'rust_pico_time/tools/export_dashboard.py')
module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
ubx=sys.argv[1]=='true';health=json.load(sys.stdin)
html=module.render((root/'main.c').read_text(),ubx)
required=set(re.findall(r'\bd\.([a-zA-Z_]\w*)',html))
assert required<=health.keys(),sorted(required-health.keys())
subprocess.run(['node',str(root/'rust_pico_time/tools/test_dashboard.js')],
 input=json.dumps(dict(html=html,health=health,ubx=ubx,expect=sys.argv[2],offline=sys.argv[3]=='true')),text=True,check=True)
"#;
    let mut child = Command::new("python3")
        .args(["-c", code, &ubx.to_string(), expected, &offline.to_string()])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(out.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
}
fn fixture(ubx: bool) -> State {
    let mut s = State::new();
    s.ip_address = [10, 254, 0, 10];
    s.wifi_link = true;
    s.wifi_rssi = -58;
    s.wifi_joins = 1;
    s.rtc_present = true;
    s.rtc_osf = false;
    s.rtc_osf_boot_read = true;
    s.rtc_osf_at_boot = false;
    s.timezone =
        pico_time_core::timezone_policy::Policy::new(pico_time_core::timezone_policy::Config {
            mode: pico_time_core::timezone_policy::Mode::Manual(
                pico_time_core::timezone::id_from_name("America/Chicago").unwrap(),
            ),
            ..pico_time_core::timezone_policy::Config::DEFAULT
        })
        .view();
    if ubx {
        s.ubx_pvt = Some(pico_time_core::ubx::NavPvt {
            satellites: 18,
            fix_type: 3,
            flags: 1,
            valid: 7,
            pdop_100: 80,
            ..Default::default()
        });
    } else {
        s.gga = Some(pico_time_core::gnss::Gga {
            fix_quality: 1,
            satellites: 12,
            hdop: 0.8,
            altitude_m: 5.2,
            position_valid: true,
            lat_e7: 300_927_000,
            lon_e7: -937_199_000,
        });
    }
    s
}
fn lock(s: &mut State) {
    for n in 1..=120 {
        let edge = n * 1_000_000_000;
        s.clock.pulse(edge);
        s.clock.fix(
            1_795_200_000 + n as i64,
            edge + 20_000_000,
            edge + 100_000_000,
        );
        s.clock.rtc_edge(edge + 300_000_000);
        s.rtc_sqw_observed_ns = edge + 300_000_000;
    }
}
#[test]
fn l76k_c_dashboard_renders_actual_locked_snapshot() {
    let mut s = fixture(false);
    lock(&mut s);
    check(s, 120_500_000_000, false, "GPS disciplined", false);
}
#[test]
fn ubx_c_dashboard_renders_actual_locked_snapshot() {
    let mut s = fixture(true);
    lock(&mut s);
    check(s, 120_500_000_000, true, "GPS disciplined", false);
}
#[test]
fn cold_snapshot_and_offline_failure_are_explicit() {
    let s = fixture(false);
    check(s, 0, false, "Unqualified", false);
    check(s, 0, false, "", true);
}
#[test]
fn rtc_holdover_is_labeled_without_claiming_gps_precision() {
    let mut s = fixture(false);
    lock(&mut s);
    for n in 121..=125 {
        let t = n * 1_000_000_000 + 300_000_000;
        s.clock.rtc_edge(t);
        s.rtc_sqw_observed_ns = t;
    }
    check(s, 125_500_000_000, false, "RTC holdover", false);
}
