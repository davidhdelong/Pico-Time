#pragma once
#include <stdbool.h>
#include <stdint.h>

#define P4_STABILITY_TAUS 4u
#define P4_STABILITY_POINTS 4097u
#define P4_STABILITY_MIN_TERMS 32u
extern const uint32_t p4_stability_tau_s[P4_STABILITY_TAUS];
/* Qualified 1 Hz PPS phase, in nominal local-counter ns relative to a 1 s
 * GPS grid. This measures the local timer against GPS, including reference
 * noise/quantization. It does not measure absolute UTC or NTP client accuracy. */
typedef struct {
    int64_t phase[P4_STABILITY_POINTS], current_phase;
    double squares[P4_STABILITY_TAUS], compensation[P4_STABILITY_TAUS];
    uint64_t last_edge_ns, observations;
    uint32_t count,next,resets;
} p4_stability_t;
typedef struct {
    double adev_ppb[P4_STABILITY_TAUS];
    uint32_t terms[P4_STABILITY_TAUS],window_s,valid_mask,resets;
    uint64_t observed_s;
} p4_stability_status_t;
/* O(1) reset: old ring contents are inaccessible until replaced. */
void p4_stability_reset(p4_stability_t *s);
bool p4_stability_observe(p4_stability_t *s,uint64_t edge_ns);
p4_stability_status_t p4_stability_status(const p4_stability_t *s);
