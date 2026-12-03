#pragma once
#include <stdbool.h>
#include <stdint.h>

/* A small online supervised frequency predictor. Training and validation are
 * volatile; this module cannot qualify UTC, extend holdover or access flash. */
#define P4_LEARN_BLOCK 16u
#define P4_LEARN_WINDOW 32u
#define P4_LEARN_MIN_BLOCKS 8u
#define P4_LEARN_VALIDATION 64u
#define P4_LEARN_MAX_CORRECTION_NS 2000.0
typedef struct {
    double blocks[P4_LEARN_WINDOW];
    double errors_ml[P4_LEARN_VALIDATION], errors_ab[P4_LEARN_VALIDATION];
    double sum_ml, sum_ab, intercept_ns, slope_ns_s, prediction_ns, correction_ns;
    uint64_t samples, fit_sample, block_sum;
    uint32_t blocks_total, block_samples, count, next, validation_count, validation_next;
    uint32_t guard_rejections, transition_streak;
    bool fitted, prediction_valid, active;
} p4_learning_t;
typedef struct {
    double ml_rmse_ns, ab_rmse_ns, correction_ns, prediction_ns, drift_ns_s;
    uint32_t blocks, validation_samples, guard_rejections;
    bool fitted, active;
} p4_learning_status_t;
void p4_learning_reset(p4_learning_t *l);
/* Call only for accepted intervals with qualified GPS UTC/PPS. ab_prediction
 * is the baseline prediction made BEFORE this interval was observed. */
uint32_t p4_learning_observe(p4_learning_t *l, uint32_t measured_ns,
    int64_t ab_prediction, uint32_t ab_period_ns);
p4_learning_status_t p4_learning_status(const p4_learning_t *l);
const char *p4_learning_mode(const p4_learning_status_t *s);
