#pragma once
#include <stdbool.h>
#include <stdint.h>
/* Local-counter phase PLL. Raw capture and frequency estimators remain separate.
 * All state is volatile; GPS qualification remains the clock's responsibility. */
typedef struct {
    uint64_t anchor_ns, raw_ns;
    double fractional_ns, integral_ns;
    int64_t residual_ns, displacement_ns, suspect_ns;
    uint32_t period_ns, samples, rejected, reacquisitions, resets, suspects;
    bool active;
} p4_phase_t;
void p4_phase_reset(p4_phase_t *p);
void p4_phase_observe(p4_phase_t *p,uint64_t edge,uint32_t frequency_period);
