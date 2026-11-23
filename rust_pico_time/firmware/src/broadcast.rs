//! C-compatible optional UDP health payload, formatted from a RAM snapshot.
use crate::status::State;
use core::fmt::Write as _;
use pico_time_core::{
    broadcast::{self, Counters},
    timing::{self, Quality},
    NS,
};

pub const CAPACITY: usize = 2200;
pub const PREFIX_CAPACITY: usize = 1800;

pub struct Network<'a> {
    pub host: &'a str,
    pub ip: &'a str,
    pub link: bool,
}

struct Base<'a> {
    host: &'a str,
    unix: u32,
    synced: bool,
    src: &'static str,
    clock_state: &'static str,
    pps: bool,
    pps_time: bool,
    pll: bool,
    pll_us: u32,
    quality: Quality,
    rmc_age_ms: i64,
    nonce: u32,
}
fn age(now: u64, then: u64) -> i64 {
    if then > 0 && now >= then {
        ((now - then) / 1_000_000) as i64
    } else {
        -1
    }
}
impl<'a> Base<'a> {
    fn new(s: &State, now: u64, host: &'a str, nonce: u32) -> Self {
        let selected = s.clock.selected(now);
        let quality = if s.clock.uncertainty_ns(now) == u64::MAX {
            Quality::None
        } else {
            selected.quality
        };
        Self {
            host,
            unix: selected.ns().map_or(0, |t| (t / NS) as u32),
            synced: selected.valid && quality.stratum() < 16,
            src: if selected.quality.is_rtc() {
                "RTC"
            } else {
                "GPS"
            },
            clock_state: match selected.quality {
                Quality::Pps => "LOCKED",
                Quality::RtcSqw | Quality::CoarseRtc => "HOLDOVER",
                Quality::CoarseGps => "ACQUIRE",
                Quality::None => "UNLOCKED",
            },
            pps: timing::edge_fresh(now, s.clock.last_pps, 1_500_000_000),
            pps_time: s.clock.raw_pps_locked(now),
            pll: s.clock.servo.valid,
            pll_us: ((s.clock.servo.period_ns + 500) / 1000) as u32,
            quality,
            rmc_age_ms: age(now, s.clock.last_utc_message_ns),
            nonce,
        }
    }
    fn refid(&self) -> &'static str {
        match self.quality {
            Quality::Pps => "GPS ",
            Quality::RtcSqw => "RTC ",
            _ => "LOCL",
        }
    }
}

fn full<const N: usize>(
    s: &State,
    now: u64,
    b: &Base<'_>,
    net: &Network<'_>,
    out: &mut heapless::String<N>,
) -> core::fmt::Result {
    let nav = s.navigation;
    let (fix, fixq, sats, hdop, pdop, alt) = if let Some(p) = s.ubx_pvt {
        (
            p.has_position(),
            p.fix_type,
            p.satellites,
            -1.,
            (p.pdop_100 as f32 / 100.) as f64,
            (p.height_msl_mm as f32 / 1000.) as f64,
        )
    } else if let Some(g) = s.gga {
        (
            g.fix_quality > 0,
            g.fix_quality,
            g.satellites,
            nav.hdop as f64,
            nav.pdop as f64,
            g.altitude_m as f64,
        )
    } else {
        (false, 0, 0, nav.hdop as f64, nav.pdop as f64, -1.)
    };
    let position = s.position;
    let lat_ok = position.is_some_and(|p| p.valid());
    let lat = position.map_or(0., |p| (p.latitude_e7 as f64 / 1e7) as f32 as f64);
    let lon = position.map_or(0., |p| (p.longitude_e7 as f64 / 1e7) as f32 as f64);
    write!(out,"{{\"host\":\"{}\",\"unix\":{},\"synced\":{},\"src\":\"{}\",\"clock_state\":\"{}\",\"fix\":{fix},\"fixq\":{fixq},\"sats\":{sats},\"hdop\":{hdop:.2},\"pdop\":{pdop:.2},\"vdop\":{:.2},\"lat\":{lat:.6},\"lon\":{lon:.6},\"alt_m\":{alt:.2},\"lat_ok\":{lat_ok},\"lon_ok\":{lat_ok},\"nonce\":{},\"uptime_s\":{},\"wifi_link\":{},\"wifi_rssi\":{},\"ip\":\"{}\",\"gps_line_drops\":{},\"sntp_quality\":\"{}\",\"sntp_stratum\":{},\"sntp_refid\":\"{}\",\"rmc_age_ms\":{},\"rmc_pps_offset_us\":{},\"rmc_pps_window_us\":{}",
        b.host,b.unix,b.synced,b.src,b.clock_state,nav.vdop,b.nonce,(now/1_000_000_000) as u32,net.link,s.wifi_rssi,net.ip,s.gps_line_drops,b.quality.name(),b.quality.stratum(),b.refid(),b.rmc_age_ms,s.clock.message_phase.average_us,s.clock.message_phase.window_us)?;
    let rtc_age = age(now, s.clock.rtc_mono);
    let rtc_sqw = timing::edge_fresh(now, s.clock.rtc_mono, 2_500_000_000);
    let rtc_time = s.clock.rtc_qualified(now);
    // An RTC-derived served clock cannot independently validate itself.
    let reference = if s.clock.source_quality(now).is_rtc() {
        s.clock.fresh_gps_calendar(now)
    } else {
        s.clock.utc_ns(now).map(|utc| utc / NS)
    };
    let rtc_offset = reference
        .zip(s.clock.rtc_epoch_at(now))
        .map(|(utc, rtc)| utc - rtc);
    let rtc_offset_us = if rtc_time {
        s.clock.rtc_phase.offset_ns / 1000
    } else {
        rtc_offset.map_or(-1, |v| v * 1_000_000)
    };
    write!(out,",\"rtc_offset_s\":{},\"rtc_offset_us\":{rtc_offset_us},\"rtc_sqw\":{rtc_sqw},\"rtc_sqw_time\":{rtc_time},\"rtc_sqw_age_ms\":{rtc_age},\"rtc_sqw_phase_us\":{},\"rtc_sqw_rephase_count\":0",
        rtc_offset.unwrap_or(-1),s.clock.rtc_phase.offset_ns/1000)?;
    let servo = s.clock.servo;
    let (min, max) = servo.jitter_range_ns();
    write!(out,",\"pps_jitter_us\":{},\"pps_jitter_min_us\":{},\"pps_jitter_max_us\":{},\"pps_jitter_rms_us\":{},\"pps_jitter_ns\":{},\"pps_jitter_min_ns\":{min},\"pps_jitter_max_ns\":{max},\"pps_jitter_rms_ns\":{},\"pll_phase_error_ns\":{},\"ab_innovation_ns\":{},\"pps_period_error_ns\":{},\"pps_dma_overruns\":{},\"pps_jitter_samples\":{},\"accuracy_mode\":{},\"pll_filter_shift\":{},\"discipline_mode\":\"{}\",\"ab_servo_valid\":{},\"ab_period_ns\":{},\"ab_rate_ns_per_sec\":{},\"ab_median_ns\":{},\"ab_mad_ns\":{},\"ab_outlier_threshold_ns\":{},\"ab_rejected\":{},\"ab_alpha_shift\":{},\"ab_beta_shift\":{}",
        servo.jitter_last_ns/1000,min/1000,max/1000,s.clock.accuracy.rms_us,servo.jitter_last_ns,servo.jitter_rms_ns(),s.clock.phase_ns,servo.innovation_ns,servo.period_error_ns,s.pps_dma_overruns,servo.jitter_count,s.clock.accuracy.active,s.clock.accuracy.filter_shift,
        if b.pps {if servo.valid {"TRACKING"}else{"ACQUIRE"}}else if b.pps_time {"HOLDOVER"}else{"ACQUIRE"},
        servo.valid,servo.period_ns,servo.rate_ns_per_sec,servo.median_ns(),servo.mad_ns(),servo.threshold_ns(),servo.rejected,pico_time_core::servo::ALPHA_SHIFT,pico_time_core::servo::BETA_SHIFT)?;
    let rtc_state = if !s.rtc_present {
        "MISSING"
    } else if s.rtc_osf || s.rtc_conversion_failed {
        "FAULT"
    } else if rtc_time && b.quality.is_rtc() {
        "HOLDOVER"
    } else if rtc_time {
        "LOCKED"
    } else if s.rtc_sync_ns.is_some() {
        "TRACKING"
    } else {
        "INIT"
    };
    write!(out,",\"pps\":{},\"pps_time\":{},\"pps_age_ms\":{},\"pll\":{},\"pll_us\":{},\"rtc_sync_age_ms\":{},\"rtc_aging\":{},\"rtc_status\":{},\"rtc_state\":\"{rtc_state}\"",
        b.pps,b.pps_time,age(now,s.clock.last_pps),b.pll,b.pll_us,s.rtc_sync_ns.map_or(-1, |t|age(now,t)),s.rtc_aging,s.rtc_present&&!s.rtc_osf)?;
    Ok(())
}

fn compact<const N: usize>(
    s: &State,
    b: &Base<'_>,
    counters: &Counters,
    out: &mut heapless::String<N>,
) -> core::fmt::Result {
    out.clear();
    write!(out,"{{\"host\":\"{}\",\"unix\":{},\"synced\":{},\"src\":\"{}\",\"clock_state\":\"{}\",\"pps\":{},\"pps_time\":{},\"pll\":{},\"pll_us\":{},\"sntp_quality\":\"{}\",\"sntp_stratum\":{},\"sntp_refid\":\"{}\",\"gps_line_drops\":{},\"rmc_age_ms\":{},\"rtc_status\":{},\"nonce\":{},\"health_compact\":true,\"health_fmt_drop_count\":{},\"health_alloc_fail_count\":{},\"health_send_err_count\":{},\"health_rtc_busy_count\":{}",
        b.host,b.unix,b.synced,b.src,b.clock_state,b.pps,b.pps_time,b.pll,b.pll_us,b.quality.name(),b.quality.stratum(),b.refid(),s.gps_line_drops,b.rmc_age_ms,s.rtc_present&&!s.rtc_osf,b.nonce,counters.format_drops,counters.allocation_failures,counters.send_errors,counters.rtc_busy)
}

pub fn packet<const N: usize>(
    s: &State,
    now: u64,
    net: Network<'_>,
    nonce: u32,
    crc: bool,
    counters: &mut Counters,
    out: &mut heapless::String<CAPACITY>,
) -> core::fmt::Result {
    out.clear();
    let b = Base::new(s, now, net.host, nonce);
    let mut prefix = heapless::String::<N>::new();
    if full(s, now, &b, &net, &mut prefix).is_err() || prefix.len() >= N {
        counters.format_drops = counters.format_drops.wrapping_add(1);
        compact(s, &b, counters, &mut prefix)?;
        if prefix.len() >= N {
            return Err(core::fmt::Error);
        }
    }
    let result = broadcast::finish(&prefix, crc, out);
    if result.is_err() {
        counters.format_drops = counters.format_drops.wrapping_add(1);
    }
    result
}
