#![no_std]
#![forbid(unsafe_code)]

pub mod aging;
pub mod broadcast;
pub mod calendar_drift;
pub mod capture_ring;
pub mod clock;
pub mod constellation;
pub mod edge_observer;
pub mod frequency_learning;
pub mod gnss;
pub mod http_request;
pub mod indicators;
pub mod message_phase;
pub mod ntp;
pub mod network_time;
pub mod pps_regression;
pub mod rtc;
pub mod serial;
pub mod servo;
pub mod sqw_capture;
pub mod timezone;
pub mod timezone_policy;
pub mod timing;
pub mod trim32k;
pub mod ubx;
pub mod uncertainty;
pub mod usb_policy;
pub mod wwvb;

pub const NS: i64 = 1_000_000_000;

/// Gregorian UTC calendar; leap seconds are rejected, never normalized silently.
pub fn epoch(year: u16, month: u8, day: u8, hour: u8, min: u8, sec: u8) -> Option<i64> {
    if !(2000..=2099).contains(&year)
        || !(1..=12).contains(&month)
        || hour > 23
        || min > 59
        || sec > 59
    {
        return None;
    }
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let md = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if day == 0 || day > md[month as usize - 1] {
        return None;
    }
    let y = year as i64 - i64::from(month <= 2);
    let era = y / 400;
    let yoe = y - era * 400;
    let mp = month as i64 + if month > 2 { -3 } else { 9 };
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + (153 * mp + 2) / 5 + day as i64
        - 1
        - 719468;
    Some(days * 86400 + hour as i64 * 3600 + min as i64 * 60 + sec as i64)
}

pub fn civil(seconds: i64) -> (u16, u8, u8, u8, u8, u8) {
    let z = seconds.div_euclid(86400) + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    y += i64::from(m <= 2);
    let rem = seconds.rem_euclid(86400);
    (
        y as u16,
        m as u8,
        d as u8,
        (rem / 3600) as u8,
        (rem / 60 % 60) as u8,
        (rem % 60) as u8,
    )
}
pub mod wwvb_settings;
pub mod wwvb_storage;
