#pragma once

#include <stdbool.h>
#include <stdint.h>

#define P4_REGRESSION_WINDOW 64u
#define P4_REGRESSION_MIN_EDGES 16u

typedef struct {
    uint64_t edges[P4_REGRESSION_WINDOW];
    unsigned next, count;
    uint32_t period_ns, prunes;
    double rate_sigma_ppb, residual_sigma_ns;
    bool ready;
} p4_regression_t;

void p4_regression_reset(p4_regression_t *r);
bool p4_regression_observe(p4_regression_t *r, uint64_t edge);
