#pragma once

#include <stdbool.h>
#include <stdint.h>

#define P4_KALMAN_HORIZONS 4
#define P4_REGRESSION_WINDOW 64
#define P4_KALMAN_WARMUP 60

typedef struct {
    uint64_t samples;
    double pll_squared_ns, kalman_squared_ns;
    double pll_peak_ns, kalman_peak_ns;
    double regression_squared_ns, regression_peak_ns, regression_bound_sum_ns;
    uint64_t regression_covered;
} p4_kalman_score_t;

typedef struct {
    uint64_t edge_ns;
    double pll_offset_ns, pll_period_ns, kalman_offset_ns, kalman_period_ns;
    double regression_offset_ns, regression_period_ns, regression_sigma_ns;
    unsigned age_s, regression_samples;
} p4_kalman_forecast_t;

typedef struct {
    double pll_ns, kalman_ns, regression_ns, regression_bound_ns;
} p4_forecast_errors_t;

typedef enum {
    P4_DROPOUT_IDLE, P4_DROPOUT_RUNNING, P4_DROPOUT_COMPLETE,
    P4_DROPOUT_CANCELLED, P4_DROPOUT_REFERENCE_LOST,
} p4_dropout_state_t;

typedef struct {
    p4_dropout_state_t state;
    unsigned duration_s;
    uint64_t last_reference_ns;
    p4_kalman_forecast_t origin;
    p4_kalman_score_t score;
    p4_forecast_errors_t latest;
} p4_dropout_test_t;

typedef struct {
    uint64_t last_edge_ns, resets, rejected;
    unsigned warmup;
    double offset_ns, period_ns, p00, p01, p11;
    uint64_t regression_edges[P4_REGRESSION_WINDOW];
    unsigned regression_next, regression_count;
    uint64_t regression_prunes;
    double regression_rate_ppb, regression_rate_sigma_ppb;
    p4_kalman_forecast_t forecast[P4_KALMAN_HORIZONS];
    p4_kalman_score_t score[P4_KALMAN_HORIZONS];
    p4_dropout_test_t dropout;
} p4_kalman_t;

extern const unsigned p4_kalman_horizon_s[P4_KALMAN_HORIZONS];
void p4_kalman_gap(p4_kalman_t *k);
void p4_kalman_observe(p4_kalman_t *k, uint64_t edge_ns, uint64_t pll_anchor_ns,
                       uint32_t pll_period_ns, bool qualified);
bool p4_dropout_start(p4_kalman_t *k, uint64_t now_ns, unsigned duration_s);
bool p4_dropout_cancel(p4_kalman_t *k);
