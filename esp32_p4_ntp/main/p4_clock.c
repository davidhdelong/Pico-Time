#include "p4_clock.h"
#include <math.h>
#include <string.h>
#include <stdlib.h>

static uint32_t median(const uint32_t *v, uint32_t n) {
    uint32_t a[P4_INTERVALS];
    memcpy(a, v, n * sizeof(*a));
    for (uint32_t i = 1; i < n; ++i) {
        uint32_t x = a[i], j = i;
        while (j && a[j - 1] > x) { a[j] = a[j - 1]; --j; }
        a[j] = x;
    }
    return a[n / 2];
}
static uint32_t mad(const p4_clock_t *c, uint32_t center) {
    uint32_t a[P4_INTERVALS];
    for (uint32_t i = 0; i < c->count; ++i)
        a[i] = c->intervals[i] > center ? c->intervals[i] - center : center - c->intervals[i];
    return median(a, c->count);
}
p4_servo_statistics_t p4_clock_servo_statistics(const p4_clock_t *c) {
    p4_servo_statistics_t s={.median_ns=c->count ? median(c->intervals,c->count) : c->servo_period_ns};
    s.mad_ns=c->count ? mad(c,s.median_ns) : 0;
    s.threshold_ns=(uint64_t)s.mad_ns*6;
    if(s.threshold_ns<50000)s.threshold_ns=50000;
    return s;
}
static void reset_association(p4_clock_t *c) {
    c->association_count = c->association_next = c->association_samples = 0;
    c->association_latency_ns = 0;
    c->association_window_ns = 900000000u;
    c->association_edge_ns = 0;
}
void p4_clock_init(p4_clock_t *c, uint64_t bound) {
    memset(c, 0, sizeof(*c)); c->capture_bound_ns = bound;
    c->period_ns = c->servo_period_ns = 1000000000u;
    reset_association(c);
}
void p4_clock_fault(p4_clock_t *c) {
    ++c->capture_faults; ++c->generation;
    c->edge_ns = c->trusted_ns = 0; c->epoch_known = false;
    c->servo_valid = false; c->count = c->next = c->samples = 0;
    memset(&c->recovery, 0, sizeof(c->recovery));
    reset_association(c);
    p4_learning_reset(&c->learning);c->period_ns=c->servo_period_ns;
}
bool p4_clock_utc(p4_clock_t *c, int64_t epoch, uint64_t message_ns) {
    /* A sentence describes the preceding rising PPS. Fail closed outside
     * that association window, including task/queue backlog. */
    if (!c->edge_ns || message_ns < c->edge_ns || message_ns - c->edge_ns >= 900000000ULL) {
        ++c->association_rejected;
        return false;
    }
    /* Relearn after a UTC interruption, even if PPS itself remained healthy.
     * Only accepted samples train the filter; UART outliers cannot widen it. */
    if (c->message_ns && message_ns > c->message_ns && message_ns-c->message_ns >= 3000000000ULL)
        reset_association(c);
    uint32_t latency = (uint32_t)(message_ns-c->edge_ns);
    if (c->association_samples >= 8 &&
        llabs((int64_t)latency-c->association_latency_ns) > c->association_window_ns) {
        ++c->association_rejected;
        return false;
    }
    if (c->epoch_known && epoch != c->epoch_s) {
        ++c->generation;
        c->trusted_ns = 0;
        p4_rtc_invalidate(&c->rtc);
        memset(&c->recovery, 0, sizeof(c->recovery));
        reset_association(c);
        p4_learning_reset(&c->learning);c->period_ns=c->servo_period_ns;
    }
    if (c->association_edge_ns != c->edge_ns) {
        c->association_edge_ns = c->edge_ns;
        c->association_history[c->association_next] = latency;
        c->association_next = (c->association_next+1)%P4_INTERVALS;
        if (c->association_count < P4_INTERVALS) ++c->association_count;
        if (c->association_samples < UINT32_MAX) ++c->association_samples;
        c->association_latency_ns = median(c->association_history,c->association_count);
        uint32_t deviations[P4_INTERVALS];
        for (unsigned i=0;i<c->association_count;++i)
            deviations[i]=(uint32_t)llabs((int64_t)c->association_history[i]-c->association_latency_ns);
        uint64_t window=(uint64_t)median(deviations,c->association_count)*6+5000000;
        if (window<25000000) window=25000000;
        if (window>50000000) window=50000000;
        c->association_window_ns=c->association_samples>=8 ? (uint32_t)window : 900000000u;
    }
    c->epoch_s = epoch; c->epoch_known = true; c->message_ns = message_ns;
    return true;
}
bool p4_clock_pps(p4_clock_t *c, uint64_t ns) {
    if (c->edge_ns && (ns <= c->edge_ns || ns - c->edge_ns < 900000000ULL)) {
        ++c->rejected; return false; /* preserve genuine-edge baseline */
    }
    uint64_t delta = c->edge_ns ? ns - c->edge_ns : 0;
    int64_t baseline_prediction=(int64_t)c->servo_period_ns+c->period_rate;
    bool good = delta >= 995000000ULL && delta <= 1005000000ULL;
    if (good && c->count >= 3) {
        p4_servo_statistics_t statistics=p4_clock_servo_statistics(c);
        uint32_t center=statistics.median_ns;uint64_t threshold=statistics.threshold_ns;
        uint64_t residual = delta > center ? delta - center : center - delta;
        if (residual > threshold) { good = false; ++c->rejected; }
    }
    if (c->epoch_known && delta >= 995000000ULL && delta <= 1005000000ULL) ++c->epoch_s;
    else c->epoch_known = false;
    if (good) {
        c->intervals[c->next] = (uint32_t)delta;
        c->next = (c->next + 1) % P4_INTERVALS;
        if (c->count < P4_INTERVALS) ++c->count;
        if (c->samples < UINT32_MAX) ++c->samples;
        if (!c->servo_valid) { c->servo_period_ns = (uint32_t)delta; c->period_rate = 0; c->servo_valid = true; }
        else {
            int64_t prediction = (int64_t)c->servo_period_ns + c->period_rate;
            c->innovation_ns = (int64_t)delta - prediction;
            c->period_rate += c->innovation_ns / (1LL<<P4_AB_BETA_SHIFT);
            if (c->period_rate > 200000) c->period_rate = 200000;
            if (c->period_rate < -200000) c->period_rate = -200000;
            prediction += c->innovation_ns / (1LL<<P4_AB_ALPHA_SHIFT);
            if (prediction < 995000000) prediction = 995000000;
            if (prediction > 1005000000) prediction = 1005000000;
            c->servo_period_ns = (uint32_t)prediction;
        }
    } else if (c->edge_ns) {
        ++c->generation;
        c->count = c->next = c->samples = 0; c->servo_valid = false;
        reset_association(c);
    }
    c->edge_ns = ns;
    bool dated = c->epoch_known && ns >= c->message_ns && ns - c->message_ns < 1500000000ULL;
    if (gnss_recovery_observe(&c->recovery, ns, good && dated)) {
        c->trusted_ns = ns; c->trusted_epoch_s = c->epoch_s;
    } else if (!good) c->trusted_ns = 0;
    c->period_ns=c->servo_period_ns;
    if(c->recovery.locked && good && dated)
        c->period_ns=p4_learning_observe(&c->learning,(uint32_t)delta,baseline_prediction,c->servo_period_ns);
    else p4_learning_reset(&c->learning);
    return good;
}
p4_sample_t p4_clock_sample(p4_clock_t *c, uint64_t now) {
    p4_sample_t s = {0};
    s.pps_present = timing_edge_fresh(now, c->edge_ns, 2500000000ULL);
    s.message_fresh = timing_edge_fresh(now, c->message_ns, 3000000000ULL);
    if((c->learning.samples || c->learning.active) &&
       ((now>=c->edge_ns && !s.pps_present) || (now>=c->message_ns && !s.message_fresh))) {
        p4_learning_reset(&c->learning);c->period_ns=c->servo_period_ns;
    }
    timing_observation_t o = {.now_ns = now, .pps_ns = s.message_fresh ? c->trusted_ns : 0,
        .pps_timeout_ns = 2500000000ULL, .pps_epoch_s = c->trusted_epoch_s, .pps_period_ns = c->period_ns};
    p4_rtc_t *r = &c->rtc;
    if (r->signal.last_ns && now>=r->signal.last_ns && !timing_edge_fresh(now,r->signal.last_ns,2500000000ULL)) {
        r->signal.valid=false;r->signal.good_blocks=0;r->signal.base_ns=0;
    }
    if (r->edge_ns && !timing_edge_fresh(now,r->raw_edge_ns,2500000000ULL) && now>=r->raw_edge_ns)
        p4_rtc_invalidate(r);
    o.rtc_valid=p4_rtc_qualified(r,now);o.rtc_edge_ns=r->edge_ns;o.rtc_timeout_ns=2500000000ULL;
    o.rtc_qualified_ns=r->reference_ns;o.rtc_epoch_s=r->epoch_s;o.rtc_phase_ns=r->phase.offset_ns;
    o.rtc_period_ns=r->period_ns;o.rtc_jitter_ns=r->phase.jitter_ns+r->capture_bound_ns;
    o.rtc_reference_error_ns=r->reference_error_ns;
    o.rtc_fast_ppm=r->frequency.valid ? r->frequency.frequency_error_ppm : 0;
    o.rtc_uncertainty_ppm=r->frequency.valid ? fmax(5.0,r->frequency.uncertainty_ppm) : 5.0;
    o.coarse_valid=r->calendar_valid && timing_edge_fresh(now,r->calendar_ns,2500000000ULL);
    o.coarse_rtc=true;o.coarse_epoch_s=r->calendar_s;
    s.time = timing_select(&o, &c->holdover, &c->continuity);
    s.locked = s.time.valid && s.time.quality == SNTP_QUALITY_PPS;
    if (s.locked) {
        uint32_t center = c->count ? median(c->intervals, c->count) : c->period_ns;
        double square = 0;
        for (uint32_t i = 0; i < c->count; ++i) {
            double e = (double)c->intervals[i] - center; square += e * e;
        }
        s.uncertainty = ntp_pps_uncertainty(now - c->trusted_ns, c->capture_bound_ns,
            c->count ? (uint64_t)sqrt(square / c->count) : 0,
            c->count ? mad(c, center) : 0, c->innovation_ns, c->samples, c->continuity.residual_ns);
        /* Learning never reduces the baseline error allowance. Account for
         * the exact served-period departure, including integer rounding. */
        uint64_t departure=(uint64_t)llabs((int64_t)c->period_ns-c->servo_period_ns);
        double error_rate=1e9*(double)departure/((double)c->period_ns*c->servo_period_ns);
        uint64_t extra=departure ? (uint64_t)ceil((double)(now-c->trusted_ns)*error_rate)+1 : 0;
        s.uncertainty.growth_ns=ntp_saturating_add(s.uncertainty.growth_ns,extra);
        s.uncertainty.total_ns=ntp_saturating_add(s.uncertainty.total_ns,extra);
        s.uncertainty.frequency_uncertainty_ppm+=error_rate*1e6;
    } else if (s.time.quality==SNTP_QUALITY_RTC_SQW) {
        s.uncertainty.age_ns=now>=r->reference_ns ? now-r->reference_ns : 0;
        s.uncertainty.frequency_uncertainty_ppm=c->holdover.frequency_uncertainty_ppm;
        s.uncertainty.total_ns=ntp_saturating_add(rtc_holdover_error_ns(&c->holdover,now),
            (uint64_t)llabs(c->continuity.residual_ns));
    } else s.uncertainty.total_ns = UINT64_MAX;
    return s;
}
static void stamp(uint8_t *p, selected_time_t s) {
    if (!s.valid) { memset(p, 0, 8); return; }
    ntp_write_u32(p, (uint32_t)(s.unix_sec + 2208988800LL));
    ntp_write_u32(p + 4, s.fraction);
}
bool p4_ntp_reply(p4_clock_t *c, const uint8_t *req, size_t len,
                  uint64_t rx, uint64_t tx, uint8_t out[48]) {
    if (!req || !out || len < 48 || len > 512 || (req[0] & 7u) != 3 ||
        ((req[0] >> 3) & 7u) < 3 || ((req[0] >> 3) & 7u) > 4 || tx < rx) return false;
    p4_sample_t a = p4_clock_sample(c, rx), b = p4_clock_sample(c, tx);
    memset(out, 0, 48); memcpy(out + 24, req + 40, 8);
    stamp(out + 32, a.time); stamp(out + 40, b.time);
    bool ap=a.time.valid && timing_stratum(a.time.quality)<16;
    bool bp=b.time.valid && timing_stratum(b.time.quality)<16;
    if (ap) ntp_write_u32(out + 16, (uint32_t)((a.locked ? c->trusted_epoch_s : c->rtc.reference_s) + 2208988800LL));
    ntp_response_header(out, a.time.quality, b.time.quality, ap, bp, 0,
                        a.uncertainty.total_ns, b.uncertainty.total_ns);
    return true;
}

p4_clock_view_t p4_clock_view(p4_clock_t *c,uint64_t now) {
    p4_clock_view_t v={.sample=p4_clock_sample(c,now),.now_ns=now,.generation=c->generation};
    v.utc_rate=c->continuity.initialized?c->continuity.rate:1.0;
    v.reference_s=v.sample.locked?c->trusted_epoch_s:c->rtc.reference_s;
    return v;
}
bool p4_clock_stamp(const p4_clock_view_t *v,uint64_t event,uint64_t *ntp) {
    if(!v->sample.time.valid||!isfinite(v->utc_rate)||v->utc_rate<0.999||v->utc_rate>1.001)return false;
    bool forward=event>=v->now_ns;uint64_t delta=forward?event-v->now_ns:v->now_ns-event;
    if(delta>(forward?20000ULL:250000000ULL))return false;
    uint64_t base=((uint64_t)(uint32_t)(v->sample.time.unix_sec+2208988800LL)<<32)|v->sample.time.fraction;
    uint64_t offset=(uint64_t)((double)delta*v->utc_rate*(4294967296.0/1e9));
    *ntp=forward?base+offset:base-offset;return true;
}
