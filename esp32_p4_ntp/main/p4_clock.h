#pragma once
#include <stddef.h>
#include <stdint.h>
#include <stdbool.h>
#include "p4_rtc.h"
#include "p4_regression.h"
#include "p4_phase.h"
#include "p4_stability.h"
#include "../../ubx.h"
#include "../../ntp_uncertainty.h"
#define P4_INTERVALS 17u
typedef struct {
    uint64_t edge_ns, message_ns, trusted_ns, capture_bound_ns;
    uint64_t raw_edge_ns, trusted_raw_ns, pps_sequence;
    int32_t trusted_qerr_ns;
    uint32_t last_interval_ns, frequency_suspects, frequency_suspect_period;
    struct {
        int64_t epoch_s;
        uint64_t received_ns;
        int32_t qerr_ps, applied_ns;
        uint32_t applied, rejected, unavailable;
        bool pending, active;
    } pulse;
    int64_t epoch_s, trusted_epoch_s, innovation_ns;
    uint32_t period_ns, frequency_period_ns, intervals[P4_INTERVALS], count, next, samples;
    uint64_t rejected, capture_faults;
    uint32_t generation, phase_generation;
    uint64_t latency_candidate_sequence, pre_outlier_edge_ns;
    uint32_t latency_candidate_ns;
    uint32_t association_latency_ns, association_window_ns, association_samples;
    uint32_t association_history[P4_INTERVALS], association_count, association_next;
    uint64_t association_edge_ns, association_rejected;
    uint64_t association_order_rejected, association_latency_rejected, association_stale_pps;
    bool epoch_known, frequency_seeded, phase_previous_outlier;
    gnss_recovery_t recovery;
    utc_continuity_t continuity;
    rtc_holdover_t holdover;
    p4_rtc_t rtc;
    p4_stability_t stability;
    p4_phase_t phase;
    p4_regression_t regression;
} p4_clock_t;
typedef struct {
    selected_time_t time;
    ntp_uncertainty_t uncertainty;
    bool locked, pps_present, message_fresh;
} p4_sample_t;
typedef struct {uint32_t median_ns,mad_ns;uint64_t threshold_ns;} p4_servo_statistics_t;
p4_servo_statistics_t p4_clock_servo_statistics(const p4_clock_t *c);
void p4_clock_init(p4_clock_t *c, uint64_t capture_bound_ns);
void p4_clock_fault(p4_clock_t *c);
bool p4_clock_pps(p4_clock_t *c, uint64_t edge_ns);
bool p4_clock_utc(p4_clock_t *c, int64_t epoch_s, uint64_t message_ns);
/* TIM-TP forecasts the NEXT pulse. UTC NAV-PVT remains the epoch authority. */
bool p4_clock_tim_tp(p4_clock_t *c, const ubx_tim_tp_t *pulse, uint64_t message_ns);
p4_sample_t p4_clock_sample(p4_clock_t *c, uint64_t now_ns);
bool p4_ntp_reply(p4_clock_t *c, const uint8_t *request, size_t len,
                  uint64_t rx_ns, uint64_t tx_ns, uint8_t reply[48]);

/* A single current-time observation. Packet stamps are derived from this
 * immutable view, never by rewinding shared holdover/continuity state. */
typedef struct {
    p4_sample_t sample;
    uint64_t now_ns;
    double utc_rate;
    int64_t reference_s;
    uint32_t generation, phase_generation;
} p4_clock_view_t;
p4_clock_view_t p4_clock_view(p4_clock_t *clock,uint64_t now);
/* Project the same current-time view without advancing shared model state. */
p4_clock_view_t p4_clock_read_view(const p4_clock_t *clock,uint64_t now);
bool p4_clock_stamp(const p4_clock_view_t *view,uint64_t event_ns,uint64_t *ntp);
