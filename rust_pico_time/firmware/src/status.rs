use core::fmt::Write as _;
use pico_time_core::{
    clock::Clock, indicators::Indicators, rtc, timezone, timezone_policy, timing, ubx, NS,
};

#[derive(Clone, Copy)]
pub(crate) struct State {
    pub(crate) learning: pico_time_core::frequency_learning::Status,
    pub(crate) clock: Clock,
    pub(crate) snapshot_published_ns: u64,
    pub(crate) signal: rtc::Signal32k,
    pub(crate) trim32k: pico_time_core::trim32k::TrimStatus,
    pub(crate) position: Option<timezone_policy::Position>,
    pub(crate) timezone: timezone_policy::View,
    pub(crate) display_local: bool,
    pub(crate) display_enabled: bool,
    pub(crate) http_enabled: bool,
    pub(crate) http_port: u16,
    pub(crate) ntp_request_limit: u32,
    pub(crate) aging_config: pico_time_core::aging::Config,
    pub(crate) display_brightness: u8,
    pub(crate) rtc_present: bool,
    pub(crate) rtc_osf: bool,
    pub(crate) rtc_aging: i8,
    pub(crate) rtc_temperature: f32,
    pub(crate) rtc_osf_boot_read: bool,
    pub(crate) rtc_osf_at_boot: bool,
    pub(crate) rtc_sqw_observed_ns: u64,
    pub(crate) rtc_sqw_capture: pico_time_core::sqw_capture::Statistics,
    pub(crate) rtc_drift: pico_time_core::calendar_drift::CalendarDrift,
    pub(crate) usb_configured: bool,
    pub(crate) usb_serial_valid: bool,
    pub(crate) usb_debug_log: bool,
    pub(crate) usb_rx_bytes: u64,
    pub(crate) usb_reset_requests: u64,
    pub(crate) usb_reset_failures: u64,
    pub(crate) ntp_requests: u64,
    pub(crate) ntp_responses: u64,
    pub(crate) ntp_errors: u64,
    pub(crate) ntp_limited: u64,
    pub(crate) ntp_malformed: u64,
    pub(crate) http_failures: pico_time_core::http_request::HttpFailures,
    pub(crate) http_requests: u64,
    pub(crate) gps_checksum_errors: u64,
    pub(crate) ip_address: [u8; 4],
    pub(crate) wifi_link: bool,
    pub(crate) wifi_auth: &'static str,
    pub(crate) last_network_poll: u64,
    pub(crate) wifi_joins: u64,
    pub(crate) display_errors: u64,
    pub(crate) display_updates: u64,
    pub(crate) display_pps_latency_us: u64,
    pub(crate) led_updates: u64,
    pub(crate) led_on: bool,
    pub(crate) led_pps_latency_us: u64,
    pub(crate) pps_trigger_gpio: i8,
    pub(crate) wifi_join_attempts: u64,
    pub(crate) wifi_join_failures: u64,
    pub(crate) wifi_join_timeouts: u64,
    pub(crate) rtc_conversion_pending: bool,
    pub(crate) rtc_conversion_failed: bool,
    pub(crate) rtc_calendar_writes: u64,
    pub(crate) rtc_aging_adjustments: u64,
    pub(crate) ubx_pvt: Option<ubx::NavPvt>,
    pub(crate) gga: Option<pico_time_core::gnss::Gga>,
    pub(crate) gga_updated_ns: u64,
    pub(crate) navigation: pico_time_core::gnss::Navigation,
    pub(crate) uart: pico_time_core::serial::Statistics,
    pub(crate) ubx_sat: ubx::NavSat,
    pub(crate) ubx_tp: ubx::TimTp,
    pub(crate) ubx_sat_updated_ns: u64,
    pub(crate) ubx_tp_updated_ns: u64,
    pub(crate) broadcast: pico_time_core::broadcast::Counters,
    pub(crate) wifi_rssi: i32,
    pub(crate) wifi_rssi_enabled: bool,
    pub(crate) wifi_rssi_updated_ns: u64,
    pub(crate) rtc_sync_ns: Option<u64>,
    pub(crate) pps_capture_faults: u32,
    pub(crate) pps_dma_overruns: u32,
    pub(crate) pps_dma_captures: u64,
    pub(crate) pps_capture_fault_reason: &'static str,
    pub(crate) gps_line_drops: u32,
}
impl State {
    pub(crate) fn capture_fault(&mut self, reason: &'static str, backlog: bool) {
        self.clock.capture_fault();
        self.pps_capture_faults = self.pps_capture_faults.saturating_add(1);
        self.pps_capture_fault_reason = reason;
        if backlog {
            self.pps_dma_overruns = self.pps_dma_overruns.saturating_add(1);
        }
    }
    pub(crate) fn navigation_position(&mut self, lat: i32, lon: i32, received: u64, now: u64) {
        let position = timezone_policy::Position {
            latitude_e7: lat,
            longitude_e7: lon,
            received_ns: received,
        };
        if position.fresh(now)
            && now - received <= 500_000_000
            && self.position.is_none_or(|old| received > old.received_ns)
        {
            self.position = Some(position);
        }
    }
    pub(crate) const fn new() -> Self {
        Self {
            learning: pico_time_core::frequency_learning::Status::EMPTY,
            clock: Clock::new(),
            snapshot_published_ns: 0,
            signal: rtc::Signal32k::new(),
            trim32k: pico_time_core::trim32k::TrimStatus::EMPTY,
            position: None,
            timezone: timezone_policy::Policy::new(timezone_policy::Config::DEFAULT).view(),
            display_local: true,
            display_enabled: true,
            http_enabled: true,
            http_port: 80,
            ntp_request_limit: 20,
            aging_config: pico_time_core::aging::Config::DEFAULT,
            display_brightness: 7,
            rtc_present: false,
            rtc_osf: true,
            rtc_aging: 0,
            rtc_temperature: 0.,
            rtc_osf_boot_read: false,
            rtc_osf_at_boot: true,
            rtc_sqw_observed_ns: 0,
            rtc_sqw_capture: pico_time_core::sqw_capture::Statistics::new(),
            rtc_drift: pico_time_core::calendar_drift::CalendarDrift::new(),
            usb_configured: false,
            usb_serial_valid: false,
            usb_debug_log: false,
            usb_rx_bytes: 0,
            usb_reset_requests: 0,
            usb_reset_failures: 0,
            ntp_requests: 0,
            ntp_responses: 0,
            ntp_errors: 0,
            ntp_limited: 0,
            ntp_malformed: 0,
            http_failures: pico_time_core::http_request::HttpFailures::ZERO,
            http_requests: 0,
            gps_checksum_errors: 0,
            ip_address: [0; 4],
            wifi_link: false,
            wifi_auth: "WPA2_AES",
            last_network_poll: 0,
            wifi_joins: 0,
            display_errors: 0,
            display_updates: 0,
            display_pps_latency_us: 0,
            led_updates: 0,
            led_on: false,
            led_pps_latency_us: 0,
            pps_trigger_gpio: -1,
            wifi_join_attempts: 0,
            wifi_join_failures: 0,
            wifi_join_timeouts: 0,
            rtc_conversion_pending: false,
            rtc_conversion_failed: false,
            rtc_calendar_writes: 0,
            rtc_aging_adjustments: 0,
            ubx_pvt: None,
            gga: None,
            gga_updated_ns: 0,
            navigation: pico_time_core::gnss::Navigation::new(),
            uart: pico_time_core::serial::Statistics::new(),
            ubx_sat: ubx::NavSat {
                total: 0,
                used: 0,
                gps_total: 0,
                gps_used: 0,
                sbas_total: 0,
                sbas_used: 0,
                galileo_total: 0,
                galileo_used: 0,
                beidou_total: 0,
                beidou_used: 0,
                qzss_total: 0,
                qzss_used: 0,
                glonass_total: 0,
                glonass_used: 0,
            },
            ubx_tp: ubx::TimTp {
                tow_ms: 0,
                tow_sub_ms: 0,
                q_err: 0,
                week: 0,
                flags: 0,
                ref_info: 0,
            },
            ubx_sat_updated_ns: 0,
            ubx_tp_updated_ns: 0,
            broadcast: pico_time_core::broadcast::Counters::new(),
            wifi_rssi: 0,
            wifi_rssi_enabled: false,
            wifi_rssi_updated_ns: 0,
            rtc_sync_ns: None,
            pps_capture_faults: 0,
            pps_dma_overruns: 0,
            pps_dma_captures: 0,
            pps_capture_fault_reason: "NONE",
            gps_line_drops: 0,
        }
    }
}
#[derive(Clone, Copy)]
pub(crate) struct BuildInfo {
    pub(crate) version: &'static str,
    pub(crate) receiver: &'static str,
    pub(crate) hostname: &'static str,
    pub(crate) rustc: &'static str,
}

pub(crate) fn health(
    s: State,
    t: u64,
    info: BuildInfo,
    out: &mut heapless::String<HEALTH_CAPACITY>,
) -> core::fmt::Result {
    let BuildInfo {
        version,
        receiver,
        hostname,
        rustc,
    } = info;
    let status = match s.clock.source_quality(t) {
        timing::Quality::Pps => "LOCKED",
        timing::Quality::RtcSqw | timing::Quality::CoarseRtc => "HOLDOVER",
        timing::Quality::CoarseGps => "ACQUIRE",
        timing::Quality::None => "UNLOCKED",
    };
    let zone = s.timezone.zone;
    let utc = s.clock.utc_ns(t).unwrap_or(0) / NS;
    let local = timezone::offset(zone, utc)
        .map(|(o, _)| utc + o as i64)
        .unwrap_or(utc);
    let (y, m, d, h, min, sec) = pico_time_core::civil(local);
    let pps = s.clock.pps_present(t);
    let gps = s.clock.gps_message_fresh(t);
    write!(out,"{{\"firmware\":\"{version}-rust-test\",\"receiver\":\"{receiver}\",\"experimental\":true,\"uptime_seconds\":{},\"clock_state\":\"{status}\",\"gps_fix\":{gps},\"pps_present\":{pps},\"stratum\":{},\"utc_epoch\":{utc},\"uncertainty_ns\":{},\"phase_ns\":{},\"frequency_ppb\":{:.3},\"pps_count\":{},\"accepted_fixes\":{},\"rejected_fixes\":{},\"rtc_present\":{},\"rtc_osf\":{},\"rtc_aging\":{},\"rtc_temperature_c\":{:.2},\"rtc_qualified\":{},\"rtc_samples\":{},\"rtc_jitter_ns\":{},\"rtc_32k_present\":{},\"rtc_32k_qualified\":{},\"rtc_32k_reports\":{},\"rtc_32k_hz\":{:.6},\"ntp_requests\":{},\"ntp_responses\":{},\"ntp_errors\":{},\"ntp_rate_limited\":{},\"http_errors\":{},\"wifi_joins\":{},\"timezone_db\":\"{}\",\"timezone_boundaries\":\"{}\",\"timezone\":\"{}\",\"local_time\":\"{y:04}-{m:02}-{d:02} {h:02}:{min:02}:{sec:02}\"}}",t/1_000_000_000,s.clock.stratum(t),s.clock.uncertainty_ns(t),s.clock.phase_ns,s.clock.frequency_ppb,s.clock.pulses,s.clock.fixes,s.clock.rejected,s.rtc_present,s.rtc_osf,s.rtc_aging,s.rtc_temperature,s.clock.rtc_qualified(t),s.clock.rtc_samples,s.clock.rtc_jitter_ns,s.signal.present(t),s.signal.qualified(t),s.signal.reports,s.signal.frequency_hz,s.ntp_requests,s.ntp_responses,s.ntp_errors,s.ntp_limited,s.http_failures.total(),s.wifi_joins,timezone::TZDB_VERSION,timezone::TZ_BOUNDARY_VERSION,timezone::name(zone))?;
    // Keep the new diagnostics separate from the legacy test payload until
    // the full C health schema is ported. No timekeeping calls into timezone code.
    let indicator = Indicators::snapshot(&s.clock, t);
    out.pop();
    write!(out,",\"wifi_auth\":\"{}\",\"wifi_hostname\":\"{}\",\"wifi_join_attempts\":{},\"wifi_join_failures\":{},\"wifi_join_timeouts\":{}",s.wifi_auth,hostname,s.wifi_join_attempts,s.wifi_join_failures,s.wifi_join_timeouts)?;
    write!(out,",\"led_mode\":\"{}\",\"indicator_phase\":{},\"indicator_pps_epoch\":{},\"led_command_on\":{},\"led_updates\":{},\"led_pps_latency_us\":{},\"pps_trigger_gpio\":{},\"tm1637_errors\":{},\"display_updates\":{},\"display_pps_latency_us\":{},\"rust_version\":\"{}\"}}",indicator.mode.name(),indicator.on,s.clock.pps_epoch().unwrap_or(0),s.led_on,s.led_updates,s.led_pps_latency_us,s.pps_trigger_gpio,s.display_errors,s.display_updates,s.display_pps_latency_us,rustc)?;
    out.pop();
    let quality = s.clock.source_quality(t);
    let (frequency_valid, fast_ppm, frequency_uncertainty) = s.clock.rtc_frequency_report();
    let error = s.clock.uncertainty_detail(t);
    let mut calibration = s.clock.calibration_status(
        t,
        s.aging_config,
        s.rtc_conversion_pending,
        s.rtc_conversion_failed,
    );
    let mut calibration_observed = s.clock.rtc_frequency.duration_ns / 1_000_000_000;
    let aging_enabled = s.aging_config.enabled;
    let max_aging_step = if s.signal.enabled {
        s.aging_config.max_step.min(1)
    } else {
        s.aging_config.max_step
    };
    let mut calibration_required = s.aging_config.window_seconds;
    let aging_per_lsb = s.aging_config.ppm_per_lsb;
    let trim = s.trim32k;
    let trim_ready = s.signal.qualified(t) && s.clock.rtc_qualified(t) && trim.ready;
    if s.signal.enabled {
        calibration_observed = trim.seconds;
        if aging_enabled {
            calibration_required = calibration_required.max(21_600);
        }
        if aging_enabled
            && s.aging_config.valid()
            && !s.rtc_conversion_pending
            && !s.rtc_conversion_failed
            && s.clock.gps_locked(t)
        {
            calibration = if trim_ready {
                if trim.candidate.is_some() {
                    "Qualified"
                } else {
                    "Holding trim"
                }
            } else if trim.seconds >= u64::from(calibration_required) {
                "Learning / uncertainty"
            } else {
                "Learning / 32 kHz"
            };
        }
    }

    write!(out,",\"clock_quality\":\"{}\",\"time_valid\":{},\"unix\":{utc},\"version\":\"{version}-rust-test\",\"synced\":{},\"src\":\"{}\",\"sntp_quality\":\"{}\",\"sntp_stratum\":{},\"pps\":{pps},\"pps_age_ms\":{},\"rmc_age_ms\":{},\"rtc_conversion_pending\":{},\"rtc_conversion_failed\":{},\"rtc_calendar_writes\":{},\"rtc_aging_adjustments\":{},\"rtc_phase_ns\":{},\"rtc_phase_rejects\":{},\"rtc_frequency_valid\":{},\"rtc_frequency_error_ppm\":{:.9},\"rtc_frequency_uncertainty_ppm\":{:.9},\"rtc_calibration_status\":\"{calibration}\",\"rtc_calibration_observed_s\":{},\"rtc_32k_samples\":{},\"rtc_32k_rejects\":{},\"rtc_32k_uncertainty_ppm\":{:.6},\"gnss_recovery_good_pulses\":{},\"slew_residual_ns\":{},\"time_source_changes\":{},\"pps_capture_bound_ns\":{},\"pps_placement_window_ns\":{},\"pps_placement_offset_ns\":{},\"pps_placement_valid\":{},\"uncertainty_valid\":{}}}",
        quality.name(),s.clock.utc_ns(t).is_some(),s.clock.stratum(t)<16,if quality.is_rtc(){"RTC"}else if quality!=timing::Quality::None{"GPS"}else{"NONE"},quality.name(),s.clock.stratum(t),
        if s.clock.last_pps>0{(t.saturating_sub(s.clock.last_pps)/1_000_000) as i64}else{-1},if s.clock.last_utc_message_ns>0{(t.saturating_sub(s.clock.last_utc_message_ns)/1_000_000) as i64}else{-1},
        s.rtc_conversion_pending,s.rtc_conversion_failed,s.rtc_calendar_writes,s.rtc_aging_adjustments,s.clock.rtc_phase.offset_ns,s.clock.rtc_phase.reject_count,frequency_valid,
        fast_ppm,frequency_uncertainty,calibration_observed,s.signal.samples,s.signal.rejects,s.signal.uncertainty_ppm,
        s.clock.recovery.good_pulses,s.clock.continuity.residual_ns,s.clock.source_changes,error.capture_ns,error.placement_window_ns,error.placement_offset_ns,error.placement_valid,error.total_ns!=u64::MAX)?;
    out.pop();
    let learning = s.learning;
    write!(out,",\"rtc_trim_32k_resets\":{},\"rtc_trim_32k_skipped\":{},\"rtc_trim_32k_last_reset\":\"{}\"",
        trim.resets, trim.skipped_reports, trim.last_reset.name())?;
    write!(out,",\"frequency_learning_active\":{},\"frequency_learning_samples\":{},\"frequency_learning_switches\":{},\"frequency_learning_guard_rejections\":{},\"frequency_learning_correction_ns\":{:.3},\"frequency_learning_rmse_ns\":{:.3},\"frequency_baseline_rmse_ns\":{:.3},\"rtc_trim_32k_samples\":{},\"rtc_trim_32k_ready\":{},\"rtc_trim_32k_ppm\":",
        learning.active && quality == timing::Quality::Pps,learning.validation_samples,learning.switches,
        learning.guard_rejections,learning.correction_ns,learning.learned_rmse_ns,learning.baseline_rmse_ns,
        trim.samples,trim_ready)?;
    if let Some(ppm) = trim.ppm {
        write!(
            out,
            "{ppm:.6},\"rtc_trim_32k_uncertainty_ppm\":{:.6}",
            trim.uncertainty_ppm
        )?;
    } else {
        out.write_str("null,\"rtc_trim_32k_uncertainty_ppm\":null")?;
    }
    if s.clock.regression_monitor {
        let fit = &s.clock.regression;
        let qualified = quality == timing::Quality::Pps;
        let ready = qualified && fit.ready;
        let frequency_source = if !qualified {
            "NO_GNSS_PPS"
        } else if learning.active {
            "LEARNING_ASSIST"
        } else {
            "ALPHA_BETA"
        };
        write!(out, ",\"frequency_source\":\"{}\",\"regression_ready\":{},\"regression_fit_samples\":{},\"regression_prunes\":{},\"regression_rate_sigma_ppb\":", frequency_source, ready, fit.count, fit.prunes)?;
        if ready {
            write!(out, "{:.3},\"regression_residual_sigma_ns\":{:.3}", fit.rate_sigma_ppb, fit.residual_sigma_ns)?;
        } else {
            out.write_str("null,\"regression_residual_sigma_ns\":null")?;
        }
    }
    let servo = &s.clock.servo;
    let (alpha_shift, beta_shift) = servo.gains();
    let (minimum, maximum) = servo.jitter_range_ns();
    write!(out,",\"discipline_mode\":\"{}\",\"ab_servo_valid\":{},\"ab_period_ns\":{},\"ab_rate_ns_per_sec\":{},\"ab_innovation_ns\":{},\"ab_median_ns\":{},\"ab_mad_ns\":{},\"ab_outlier_threshold_ns\":{},\"ab_rejected\":{},\"ab_alpha_shift\":{},\"ab_beta_shift\":{},\"pps_jitter_ns\":{},\"pps_jitter_min_ns\":{minimum},\"pps_jitter_max_ns\":{maximum},\"pps_jitter_rms_ns\":{},\"pps_jitter_samples\":{},\"pps_period_error_ns\":{}}}",
        if !pps { "NO_PPS" } else if servo.valid { "TRACKING" } else { "ACQUIRE" },
        servo.valid,servo.period_ns,servo.rate_ns_per_sec,servo.innovation_ns,servo.median_ns(),servo.mad_ns(),servo.threshold_ns(),servo.rejected,
        alpha_shift,beta_shift,servo.jitter_last_ns,servo.jitter_rms_ns(),servo.jitter_count,servo.period_error_ns)?;
    out.pop();
    write!(out,",\"sntp_requests\":{},\"sntp_responses\":{},\"sntp_errors\":{},\"sntp_malformed\":{},\"sntp_rate_limited\":{},\"ntp_malformed\":{}}}",
        s.ntp_requests,s.ntp_responses,s.ntp_errors,s.ntp_malformed,s.ntp_limited,s.ntp_malformed)?;
    out.pop();
    let sat = s.ubx_sat;
    let pvt = s.ubx_pvt.unwrap_or_default();
    let tp = s.ubx_tp;
    let (quality, nav_fix, satellites, pdop, hdop, altitude) = if let Some(p) = s.ubx_pvt {
        (
            p.fix_type,
            p.has_position(),
            p.satellites,
            p.pdop_100 as f32 / 100.,
            -1.,
            p.height_msl_mm as f32 / 1000.,
        )
    } else if let Some(g) = s.gga {
        (
            g.fix_quality,
            g.fix_quality > 0,
            g.satellites,
            s.navigation.pdop,
            s.navigation.hdop,
            g.altitude_m,
        )
    } else {
        (0, false, 0, s.navigation.pdop, s.navigation.hdop, -1.)
    };

    write!(out,",\"gnss_fix_type\":{},\"navigation_fix\":{},\"satellites\":{},\"pdop\":{:.2},\"hdop\":{:.2},\"altitude_m\":{:.3},\"ground_speed_mm_s\":{},\"ubx_time_accuracy_ns\":{},\"ubx_nano_ns\":{},\"ubx_sat_total\":{},\"ubx_sat_used\":{},\"ubx_sat_gps\":{},\"ubx_sat_galileo\":{},\"ubx_sat_beidou\":{},\"ubx_sat_glonass\":{},\"ubx_sat_qzss\":{},\"ubx_sat_sbas\":{},\"ubx_used_gps\":{},\"ubx_used_galileo\":{},\"ubx_used_beidou\":{},\"ubx_used_glonass\":{},\"ubx_used_qzss\":{},\"ubx_used_sbas\":{},\"ubx_sat_age_ms\":{},\"ubx_tim_tp_age_ms\":{},\"ubx_tim_tp_qerr_ps\":{},\"ubx_tim_tp_week\":{},\"ubx_tim_tp_tow_ms\":{},\"ubx_tim_tp_sub_ms\":{},\"ubx_tim_tp_flags\":{},\"ubx_tim_tp_ref_info\":{}}}",
        quality,nav_fix,satellites,pdop,hdop,altitude,pvt.ground_speed_mm_s,pvt.time_accuracy_ns,pvt.nano,
        sat.total,sat.used,sat.gps_total,sat.galileo_total,sat.beidou_total,sat.glonass_total,sat.qzss_total,sat.sbas_total,
        sat.gps_used,sat.galileo_used,sat.beidou_used,sat.glonass_used,sat.qzss_used,sat.sbas_used,
        if s.ubx_sat_updated_ns>0{(t.saturating_sub(s.ubx_sat_updated_ns)/1_000_000)as i64}else{-1},
        if s.ubx_tp_updated_ns>0{(t.saturating_sub(s.ubx_tp_updated_ns)/1_000_000)as i64}else{-1},
        tp.q_err,tp.week,tp.tow_ms,tp.tow_sub_ms,tp.flags,tp.ref_info)?;
    out.pop();
    write!(
        out,
        ",\"gga_age_ms\":{}}}",
        if s.gga_updated_ns > 0 {
            (t.saturating_sub(s.gga_updated_ns) / 1_000_000) as i64
        } else {
            -1
        }
    )?;
    out.pop();
    let phase = s.clock.message_phase;
    let trusted_age = if s.clock.trusted_pps > 0 {
        (t.saturating_sub(s.clock.trusted_pps) / 1_000_000) as i64
    } else {
        -1
    };
    write!(out,",\"rmc_pps_offset_us\":{},\"rmc_pps_window_us\":{},\"rmc_pps_samples\":{},\"rmc_phase_consistent\":{},\"accuracy_mode\":{},\"pps_jitter_rms_us\":{},\"pll_filter_shift\":{},\"trusted_pps_age_ms\":{trusted_age},\"trusted_pps_epoch\":{},\"raw_pps_locked\":{},\"pps_tick_count\":{}}}",
        phase.average_us,phase.window_us,phase.samples,phase.consecutive,s.clock.accuracy.active,s.clock.accuracy.rms_us,
        s.clock.accuracy.filter_shift,s.clock.reference_epoch(timing::Quality::Pps).unwrap_or(0),s.clock.raw_pps_locked(t),s.clock.pps_timing_ticks)?;
    out.pop();
    let uart = s.uart;
    write!(out,",\"uart_rx_bytes\":{},\"uart_errors\":{},\"uart_queue_overflows\":{},\"uart_generation\":{},\"uart_last_lag_us\":{},\"uart_max_lag_us\":{},\"uart_timestamp_source\":\"IRQ\"}}",
        uart.bytes,uart.hardware_errors,uart.queue_overflows,uart.generation,uart.last_lag_ns/1000,uart.maximum_lag_ns/1000)?;
    out.pop();
    let nav = s.navigation;
    write!(out,",\"vdop\":{:.2},\"gsv_gps\":{},\"gsv_glo\":{},\"gsv_gal\":{},\"gsv_bds\":{},\"gsv_qzss\":{},\"gsa_fix_gps\":{},\"gsa_fix_glo\":{},\"gsa_fix_gal\":{},\"gsa_fix_bds\":{},\"gsa_fix_gn\":{},\"nmea_used_gps\":{},\"nmea_used_glo\":{},\"nmea_used_gal\":{},\"nmea_used_bds\":{},\"nmea_used_gn\":{}}}",
        nav.vdop,nav.in_view[0],nav.in_view[1],nav.in_view[2],nav.in_view[3],nav.in_view[4],
        nav.fix_type[0],nav.fix_type[1],nav.fix_type[2],nav.fix_type[3],nav.fix_type[5],
        nav.used[0],nav.used[1],nav.used[2],nav.used[3],nav.used[5])?;
    out.pop();
    write!(
        out,
        ",\"pps_bound_pending\":{},\"pps_bound_deferrals\":{}}}",
        s.clock.pps_bound_pending(),
        s.clock.pps_bound_deferrals
    )?;
    out.pop();
    let rule = timezone::offset(zone, utc);
    write!(out,",\"timezone_mode\":\"{}\",\"timezone_lookup_valid\":{},\"timezone_source\":\"{}\",\"timezone_candidate\":\"{}\",\"timezone_candidate_count\":{},\"timezone_last_lookup_utc\":{},\"timezone_rules_out_of_range\":{},\"timezone_offset_seconds\":{},\"timezone_is_dst\":{},\"display_time_mode\":\"{}\",\"tm1637_brightness\":{}}}",
        s.timezone.mode.name(),s.timezone.valid,if s.timezone.source_gps {"GPS"}else if s.timezone.valid {"CONFIG"}else {"NONE"},
        timezone::name(s.timezone.candidate),s.timezone.candidate_count,s.timezone.last_lookup_utc.unwrap_or(0),rule.is_none(),
        rule.map_or(0, |v|v.0),rule.is_some_and(|v|v.1),if s.display_local {"LOCAL"}else {"UTC"},s.display_brightness)?;
    out.pop();
    let b = s.broadcast;
    write!(out,",\"health_fmt_drop_count\":{},\"health_alloc_fail_count\":{},\"health_send_err_count\":{},\"health_rtc_busy_count\":{},\"health_broadcast_sent\":{},\"wifi_rssi\":{},\"wifi_rssi_age_ms\":{},\"gps_line_drops\":{},\"pps_capture_faults\":{}}}",
        b.format_drops,b.allocation_failures,b.send_errors,b.rtc_busy,b.sent,s.wifi_rssi,
        if s.wifi_rssi_updated_ns>0{(t.saturating_sub(s.wifi_rssi_updated_ns)/1_000_000) as i64}else{-1},s.gps_line_drops,s.pps_capture_faults)?;
    out.pop();
    write!(
        out,
        ",\"pps_capture_mode\":\"DMA_RING\",\"pps_dma_overruns\":{},\"pps_dma_captures\":{},\"pps_capture_fault_reason\":\"{}\"}}",
        s.pps_dma_overruns, s.pps_dma_captures, s.pps_capture_fault_reason
    )?;
    out.pop();
    write!(out, ",\"wifi_rssi_enabled\":{}}}", s.wifi_rssi_enabled)?;
    out.pop();
    write!(
        out,
        ",\"pps_irq_index\":{}}}",
        pico_time_core::capture_ring::PPS_IRQ_INDEX
    )?;
    out.pop();
    write!(out,",\"uart_receiving\":{},\"uart_receive_started_ns\":{},\"uart_startup_discarded_bytes\":{},\"uart_startup_error_flags\":{}}}",
        s.uart.receiving,s.uart.receive_started_ns,s.uart.startup_discarded_bytes,s.uart.startup_error_flags)?;
    // Public names/units consumed by the original C dashboard.
    out.pop();
    let position = s.position.filter(|p| p.valid());
    let lat = position.map_or(0., |p| p.latitude_e7 as f64 / 1e7);
    let lon = position.map_or(0., |p| p.longitude_e7 as f64 / 1e7);
    write!(out,",\"build\":\"{rustc}\",\"fix\":{nav_fix},\"sats\":{satellites},\"lat\":{lat:.6},\"lon\":{lon:.6},\"lat_ok\":{},\"lon_ok\":{},\"gps_checksum_errors\":{},\"gps_rejected_fixes\":{},\"http_requests\":{},\"ip\":\"{}.{}.{}.{}\",\"uptime_s\":{},\"wifi_link\":{},\"wifi_reconnects\":{},\"wifi_reconnect_failures\":{}",
        position.is_some(),position.is_some(),s.gps_checksum_errors,s.clock.rejected,s.http_requests,s.ip_address[0],s.ip_address[1],s.ip_address[2],s.ip_address[3],t/1_000_000_000,s.wifi_link,s.wifi_joins.saturating_sub(1),s.wifi_join_failures)?;
    let http = s.http_failures;
    write!(out, ",\"http_accept_errors\":{},\"http_request_timeouts\":{},\"http_request_io_errors\":{},\"http_health_format_errors\":{},\"http_response_timeouts\":{},\"http_response_io_errors\":{}",
        http.accept, http.request_timeout, http.request_io, http.health_format,
        http.response_timeout, http.response_io)?;
    let rule = timezone::offset(zone, utc);
    let offset = rule.map_or(0, |v| v.0);
    let magnitude = offset.unsigned_abs();
    write!(out,",\"timezone_name\":\"{}\",\"timezone_offset_text\":\"{}{:02}:{:02}\",\"timezone_data_version\":\"{}\",\"timezone_boundary_version\":\"{}\",\"timezone_data_start_year\":2020,\"timezone_data_end_year\":2050",
        timezone::name(zone),if offset<0{"-"}else{"+"},magnitude/3600,(magnitude%3600)/60,timezone::TZDB_VERSION,timezone::TZ_BOUNDARY_VERSION)?;
    let rtc_status = s.rtc_present && !s.rtc_osf;
    let sqw = timing::edge_fresh(t, s.rtc_sqw_observed_ns, s.clock.reference_policy.sqw_timeout_ns);
    let rtc_time = s.clock.rtc_qualified(t);
    let selected_quality = s.clock.source_quality(t);
    let rtc_state = if !s.rtc_present {
        "MISSING"
    } else if s.rtc_osf || s.rtc_conversion_failed {
        "FAULT"
    } else if rtc_time && selected_quality.is_rtc() {
        "HOLDOVER"
    } else if rtc_time {
        "LOCKED"
    } else if s.rtc_sync_ns.is_some() {
        "TRACKING"
    } else {
        "INIT"
    };
    let holdover = s.clock.holdover;
    let holdover_age = if holdover.active {
        t.saturating_sub(holdover.start_ns) / 1_000_000_000
    } else {
        0
    };
    write!(out,",\"rtc_state\":\"{rtc_state}\",\"rtc_status\":{rtc_status},\"rtc_sqw\":{sqw},\"rtc_sqw_time\":{rtc_time},\"rtc_phase_offset_ns\":{},\"rtc_phase_jitter_ns\":{},\"rtc_holdover_active\":{},\"rtc_holdover_age_s\":{holdover_age},\"rtc_estimated_error_ns\":{},\"rtc_aging_valid\":{},\"rtc_aging_enabled\":{aging_enabled},\"rtc_temperature_valid\":{},\"rtc_calendar_write_count\":{},\"rtc_calibration_required_s\":{calibration_required},\"rtc_osf_at_boot\":{},\"rtc_osf_boot_read\":{}",
        s.clock.rtc_phase.offset_ns,s.clock.rtc_phase.jitter_ns,holdover.active,holdover.error_ns(t),s.rtc_present,s.rtc_present,s.rtc_calendar_writes,s.rtc_osf_at_boot,s.rtc_osf_boot_read)?;
    write!(out,",\"rtc_32k_enabled\":{},\"rtc_32k_valid\":{},\"rtc_32k_frequency_error_ppm\":{:.3},\"rtc_32k_sample_count\":{},\"rtc_32k_age_ms\":{}",
        s.signal.enabled,s.signal.qualified(t),s.signal.frequency_error_ppm,s.signal.samples,
        if s.signal.last_ns>0{(t.saturating_sub(s.signal.last_ns)/1_000_000) as i64}else{-1})?;
    let dispersion = pico_time_core::uncertainty::dispersion_from_ns(error.total_ns);
    let refid = match selected_quality {
        timing::Quality::Pps => "GPS ",
        timing::Quality::RtcSqw => "RTC ",
        _ => "LOCL",
    };
    write!(out,",\"clock_uncertainty_valid\":{},\"clock_uncertainty_us\":{:.3},\"ntp_root_dispersion_us\":{:.3},\"dispersion_source\":\"{refid}\",\"dispersion_base_us\":{:.3},\"dispersion_phase_us\":{:.3},\"dispersion_frequency_us\":{:.3},\"dispersion_margin_us\":{:.3},\"dispersion_slew_us\":{:.3},\"pps_observation_window_us\":{:.3},\"pps_timestamp_offset_us\":{:.3}}}",
        error.total_ns!=u64::MAX && matches!(selected_quality, timing::Quality::Pps | timing::Quality::RtcSqw),error.total_ns as f64/1000.,pico_time_core::uncertainty::dispersion_to_ns(dispersion) as f64/1000.,
        error.capture_ns as f64/1000.,error.phase_ns as f64/1000.,error.growth_ns as f64/1000.,error.margin_ns as f64/1000.,error.slew_ns as f64/1000.,error.placement_window_ns as f64/1000.,error.placement_offset_ns as f64/1000.)?;
    out.pop();
    let sqw = s.rtc_sqw_capture;
    write!(out,",\"rtc_sqw_timestamp_source\":\"IRQ\",\"rtc_sqw_irq_edges\":{},\"rtc_sqw_ambiguous_edges\":{},\"rtc_sqw_queue_overflows\":{},\"rtc_sqw_stale_edges\":{},\"rtc_sqw_max_lag_us\":{}}}",
        sqw.edges,sqw.ambiguous,sqw.overflows,sqw.stale,sqw.maximum_lag_ns/1000)?;
    out.pop();
    let d = s.clock.rtc_diagnostics();
    let timing_state = match selected_quality {
        timing::Quality::Pps if t.saturating_sub(s.clock.trusted_pps) > 1_100_000_000 => {
            "GNSS_PPS_COAST"
        }
        timing::Quality::Pps => "GNSS_PPS_LOCKED",
        timing::Quality::RtcSqw => "RTC_HOLDOVER",
        timing::Quality::CoarseRtc => "RTC_COARSE",
        timing::Quality::CoarseGps => "GPS_COARSE",
        timing::Quality::None => "UNSYNC",
    };
    let trust = match rtc_state {
        "FAULT" => "FAULT",
        "MISSING" => "MISSING",
        _ if !rtc_status => "MISSING",
        "HOLDOVER" if selected_quality == timing::Quality::RtcSqw => "TRUSTED_HOLDOVER",
        "TRACKING" | "LOCKED" => "TRACKING",
        _ => "PRESENT",
    };
    write!(out,",\"fixq\":{quality},\"sntp_send_errors\":{},\"sntp_refid\":\"{refid}\",\"timing_state\":\"{timing_state}\",\"timing_source_changes\":{},\"pll_phase_error_ns\":{},\"pps_interval_ns\":{},\"pps_jitter_us\":{},\"pps_jitter_min_us\":{},\"pps_jitter_max_us\":{},\"utc_slew_remaining_ns\":{}",
        s.ntp_errors,s.clock.source_changes,s.clock.phase_ns,NS+servo.period_error_ns,
        servo.jitter_last_ns/1000,minimum/1000,maximum/1000,s.clock.continuity.residual_ns)?;
    write!(out,",\"rtc_calendar_valid\":{},\"rtc_trust\":\"{trust}\",\"rtc_phase_error_ns\":{},\"rtc_phase_sample_count\":{},\"rtc_phase_reject_count\":{},\"rtc_reject_reason\":\"{}\",\"rtc_sqw_phase_us\":{},\"rtc_sqw_interval_ns\":{:.0},\"rtc_sqw_age_ms\":{},\"rtc_sqw_rephase_count\":0,\"rtc_drift_us_per_day_x10\":{},\"rtc_frequency_source\":\"SQW_PHASE\",\"rtc_aging_ppm_per_lsb\":{aging_per_lsb:.3}",
        d.calendar_valid,d.phase_error_ns,s.clock.rtc_phase.sample_count,d.phase_rejects,d.last_reject.name(),
        if d.phase_known {d.phase_error_ns/1000}else{0},s.clock.rtc_period_ns,
        if s.clock.rtc_mono>0{(t.saturating_sub(s.clock.rtc_mono)/1_000_000) as i64}else{-1},s.rtc_drift.estimator.us_per_day_x10())?;
    // Automatic SQW rephasing is disabled in C and Rust: calendar writes repair
    // invalid/large UTC errors only. The rephase count is consequently zero.
    write!(out,",\"rtc_32k_frequency_uncertainty_ppm\":{:.3},\"rtc_32k_reject_count\":{},\"rtc_32k_reject_reason\":{},\"rtc_32k_pico_period_ns\":{:.0},\"rtc_pico_frequency_ratio\":{:.9},\"timezone_last_lookup_age_s\":{},\"ntp_root_dispersion_ntp16_16\":{dispersion},\"ntp_root_delay_us\":0,\"dispersion_age_ms\":{:.3},\"dispersion_frequency_uncertainty_ppm\":{:.6}}}",
        s.signal.uncertainty_ppm,s.signal.rejects,s.signal.last_reject,s.signal.pico_period_ns,s.signal.pico_period_ns/1e9,
        s.timezone.last_lookup_ns.filter(|last|t>=*last).map_or(-1,|last|((t-last)/1_000_000_000) as i64),
        error.age_ns as f64/1e6,error.frequency_uncertainty_ppm)?;
    out.pop();
    write!(out,",\"usb_enabled\":true,\"usb_cdc_configured\":{},\"usb_serial_valid\":{},\"usb_debug_log\":{},\"usb_rx_bytes\":{},\"usb_reset_requests\":{},\"usb_reset_failures\":{}}}",
        s.usb_configured,s.usb_serial_valid,s.usb_debug_log,s.usb_rx_bytes,s.usb_reset_requests,s.usb_reset_failures)?;
    out.pop();
    write!(out,",\"tm1637_enabled\":{},\"http_server_enabled\":{},\"http_server_port\":{},\"ntp_requests_per_second\":{},\"rtc_aging_invert\":{},\"rtc_aging_max_step\":{},\"rtc_aging_min_samples\":{},\"rtc_aging_max_uncertainty_ppm\":{:.6}}}",
        s.display_enabled,s.http_enabled,s.http_port,s.ntp_request_limit,s.aging_config.invert,max_aging_step,s.aging_config.min_samples,s.aging_config.max_uncertainty_ppm)?;
    out.pop();
    write!(
        out,
        ",\"timing_core\":0,\"network_core\":1,\"network_snapshot_age_us\":{}}}",
        if s.snapshot_published_ns > 0 && t >= s.snapshot_published_ns {
            ((t - s.snapshot_published_ns) / 1000) as i64
        } else {
            -1
        }
    )?;
    Ok(())
}

pub(crate) const HEALTH_CAPACITY: usize = 8704;
