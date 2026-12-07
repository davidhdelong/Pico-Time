#pragma once

#include <stdbool.h>
#include <stdint.h>

#define P4_KALMAN_HORIZONS 3

typedef struct {
    uint64_t samples;
    double pll_squared_ns, kalman_squared_ns;
    double pll_peak_ns, kalman_peak_ns;
} p4_kalman_score_t;

typedef struct {
    uint64_t edge_ns;
    double pll_offset_ns, pll_period_ns, kalman_offset_ns, kalman_period_ns;
    unsigned age_s;
} p4_kalman_forecast_t;

typedef struct {
    uint64_t last_edge_ns, resets, rejected;
    unsigned warmup;
    double offset_ns, period_ns, pll_next_ns, p00, p01, p11;
    p4_kalman_forecast_t forecast[P4_KALMAN_HORIZONS - 1];
    p4_kalman_score_t score[P4_KALMAN_HORIZONS];
} p4_kalman_t;

extern const unsigned p4_kalman_horizon_s[P4_KALMAN_HORIZONS];
void p4_kalman_gap(p4_kalman_t *k);
void p4_kalman_observe(p4_kalman_t *k, uint64_t edge_ns, uint64_t pll_anchor_ns,
                       uint32_t pll_period_ns, bool qualified);
