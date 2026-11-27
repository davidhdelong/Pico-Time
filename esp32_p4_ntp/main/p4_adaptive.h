#pragma once
#include <stdbool.h>
#include <stdint.h>
#include "p4_stability.h"
#define P4_ADAPT_WINDOW 128u
#define P4_ADAPT_CANDIDATES 2u
#define P4_ADAPT_MAX_NS 500.0
#define P4_ADAPT_SLEW_NS 25.0
typedef enum {P4_ADAPT_BASELINE=0,P4_ADAPT_SLOW=1,P4_ADAPT_FAST=2,P4_ADAPT_LEARNING=3} p4_frequency_source_t;
typedef struct {double period_ns,rate_ns;bool valid;} p4_shadow_servo_t;
typedef struct {
    p4_shadow_servo_t filter[P4_ADAPT_CANDIDATES];
    double errors[4][P4_ADAPT_WINDOW],sums[4];
    double shadow_correction[2],shadow_period[2],previous_baseline,previous_learning,correction_ns;
    uint32_t count,next,streak[2],guard_rejections,switches;
    bool have_prediction;
    p4_frequency_source_t source;
} p4_adaptive_t;
typedef struct {
    double baseline_rmse_ns,learning_rmse_ns,slow_rmse_ns,fast_rmse_ns,correction_ns;
    uint32_t samples,guard_rejections,switches;
    bool noise_profile_valid;
    p4_frequency_source_t source;
} p4_adaptive_status_t;
void p4_adaptive_reset(p4_adaptive_t *a);
uint32_t p4_adaptive_observe(p4_adaptive_t *a,uint32_t measured,uint32_t baseline,
    uint32_t learned,bool learning_active,const p4_stability_status_t *stability);
p4_adaptive_status_t p4_adaptive_status(const p4_adaptive_t *a,const p4_stability_status_t *s);
const char *p4_frequency_source_name(p4_frequency_source_t source);
