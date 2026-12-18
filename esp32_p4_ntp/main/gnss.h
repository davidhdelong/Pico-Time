#pragma once
#include <stdbool.h>
#include <stdint.h>
#include "../../ubx.h"
#define P4_SEC_SIG_POLL_NS 5000000000ULL
#define P4_SEC_SIG_FRESH_NS (3 * P4_SEC_SIG_POLL_NS)
#define P4_NAV_DOP_PERIOD_S 5u
#define P4_NAV_DOP_FRESH_NS ((P4_NAV_DOP_PERIOD_S + 2ULL) * 1000000000ULL)
typedef struct {
    bool time_valid, fix, position_valid, satellites_valid;
    int64_t epoch_s;
    double latitude, longitude;
    unsigned satellites;
} p4_gnss_t;
bool p4_gnss_nmea(char *line, p4_gnss_t *out);
bool p4_gnss_ubx(const ubx_frame_t *frame, p4_gnss_t *out);
bool p4_gnss_timeutc(const ubx_frame_t *frame, const ubx_tim_tp_t *pulse,
                     uint64_t pulse_ns, int64_t *epoch);
size_t p4_gnss_ubx_uart_config(char *out, size_t capacity);
size_t p4_gnss_ubx_config(uint8_t *out, size_t capacity);
size_t p4_gnss_ubx_profile(uint8_t *out, size_t capacity, unsigned mask);
size_t p4_gnss_ubx_config_poll(uint8_t *out, size_t capacity, unsigned mask);
bool p4_gnss_profile_readback(const ubx_frame_t *frame, bool require_values, unsigned mask);
bool p4_gnss_config_readback(const ubx_frame_t *frame, bool require_values);
bool p4_gnss_config_ack(const ubx_frame_t *frame, bool *accepted);

/* Parsed receiver diagnostics and timing-source counters. */
typedef struct {
    uint64_t updated_ns, started_ns;
    unsigned total, parts, next, pending_total;
    bool complete;
} p4_gsv_t;
typedef struct {
    ubx_nav_sat_summary_t satellites;
    ubx_tim_tp_t pulse;
    ubx_nav_dop_t nav_dop;
    uint64_t satellite_ns, pulse_ns, dop_ns, nav_dop_ns, nav_pvt_ns;
    uint64_t sec_sig_ns;
    uint8_t jamming_state;
    bool jamming_enabled;
    uint8_t nav_pvt_fix_type;
    bool nav_pvt_fix_ok;
    uint32_t nav_sat_messages, tim_tp_messages, gsa_messages, gsv_messages, timeutc_accepted;
    double hdop, pdop, vdop;
    bool dop_valid, hdop_valid, satellite_valid, pulse_valid;
    p4_gsv_t gsv[7]; /* GP, GL, GA, GB/BD, GQ, GN, GI */
} p4_gnss_diagnostics_t;
bool p4_gnss_diagnostics_ubx(p4_gnss_diagnostics_t *d, const ubx_frame_t *frame, uint64_t now);
bool p4_gnss_diagnostics_nmea(p4_gnss_diagnostics_t *d, const char *line, uint64_t now);
bool p4_gnss_gsv_summary(const p4_gnss_diagnostics_t *d, uint64_t now, ubx_nav_sat_summary_t *out);
