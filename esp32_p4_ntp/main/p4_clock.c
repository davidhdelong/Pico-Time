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
    p4_kalman_gap(&c->kalman);
    ++c->capture_faults; ++c->generation;
    c->edge_ns = c->raw_edge_ns = c->trusted_ns = c->trusted_raw_ns = 0; c->epoch_known = false;
    c->servo_valid = false; c->count = c->next = c->samples = 0;
    c->alpha_remainder=c->beta_remainder=0;
    c->pulse.pending=c->pulse.active=false;c->pulse.applied_ns=0;
    memset(&c->recovery, 0, sizeof(c->recovery));
    reset_association(c);
    p4_learning_reset(&c->learning);c->period_ns=c->servo_period_ns;
    p4_stability_reset(&c->stability);p4_adaptive_reset(&c->adaptive);p4_phase_reset(&c->phase);c->phase_previous_outlier=false;c->frequency_suspects=0;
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
        p4_stability_reset(&c->stability);p4_adaptive_reset(&c->adaptive);p4_phase_reset(&c->phase);c->phase_previous_outlier=false;c->frequency_suspects=0;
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
bool p4_clock_tim_tp(p4_clock_t *c,const ubx_tim_tp_t *p,uint64_t received) {
    c->pulse.pending=false;
    if(p->flags&0x10u) {
        /* Receiver explicitly withholds qErr. This is not a rejected GPS fix
         * or a bad capture, and no host setting can assert its validity. */
        ++c->pulse.unavailable;return false;
    }
    /* Require UTC, UTC available, valid qErr, GNSS-locked pulse, known UTC
     * standard, and an integral UTC second. Never guess a GNSS/UTC offset. */
    if((p->flags&0x33u)!=3u || (p->ref_info>>4)==0 || (p->ref_info>>4)>8 ||
       p->tow_ms>=604800000u || p->tow_ms%1000 || p->tow_sub_ms ||
       llabs((int64_t)p->q_err)>1000000 || !received) {
        ++c->pulse.rejected;return false;
    }
    c->pulse.epoch_s=315964800LL+(int64_t)p->week*604800+p->tow_ms/1000;
    c->pulse.received_ns=received;c->pulse.qerr_ps=p->q_err;c->pulse.pending=true;
    return true;
}
bool p4_clock_pps(p4_clock_t *c, uint64_t ns) {
    if (c->raw_edge_ns && (ns <= c->raw_edge_ns || ns - c->raw_edge_ns < 900000000ULL)) {
        ++c->rejected; return false; /* preserve genuine-edge baseline */
    }
    c->raw_edge_ns=ns;++c->pps_sequence;
    c->pulse.active=false;c->pulse.applied_ns=0;
    if(c->pulse.pending) {
        /* qErr is actual pulse minus ideal pulse. Move the captured anchor
         * back by qErr, converting UTC ns to local counter ns. Never reuse it. */
        if(c->recovery.locked && c->epoch_known && c->pulse.epoch_s==c->epoch_s+1 &&
           ns>c->pulse.received_ns && ns-c->pulse.received_ns<1500000000ULL &&
           ns>=c->message_ns && ns-c->message_ns<1500000000ULL && ns>2000) {
            int64_t correction=llround((double)c->pulse.qerr_ps*1e-3*c->servo_period_ns/1e9);
            ns=correction>=0?ns-(uint64_t)correction:ns+(uint64_t)-correction;
            c->pulse.applied_ns=(int32_t)correction;c->pulse.active=true;++c->pulse.applied;
        } else ++c->pulse.rejected;
        c->pulse.pending=false;
    }
    uint64_t delta = c->edge_ns ? ns - c->edge_ns : 0;
    c->last_interval_ns=delta<=UINT32_MAX?(uint32_t)delta:0;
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
    bool phase_outlier=false;
    if(c->phase.active && good) {
        p4_servo_statistics_t statistics=p4_clock_servo_statistics(c);
        uint64_t threshold=(uint64_t)statistics.mad_ns*8;
        if(threshold<2000)threshold=2000;
        phase_outlier=(uint64_t)llabs((int64_t)delta-baseline_prediction)>threshold;
    }
    /* A displaced edge contaminates TWO adjacent intervals. Keep both out of
     * frequency training while retaining physical PPS and raw Allan data. */
    if(phase_outlier) {
        if(c->frequency_suspects && llabs((int64_t)delta-c->frequency_suspect_period)<=1000) {
            if(c->frequency_suspects<3)++c->frequency_suspects;
        } else c->frequency_suspects=1;
        c->frequency_suspect_period=(uint32_t)delta;
    } else c->frequency_suspects=0;
    /* Repeated consistent intervals establish a genuine oscillator-rate change;
     * otherwise a spike guard could freeze frequency acquisition indefinitely. */
    bool confirmed_rate=c->frequency_suspects>=3;
    bool train_frequency=good && (confirmed_rate || (!phase_outlier && !c->phase_previous_outlier));
    c->phase_previous_outlier=phase_outlier && !confirmed_rate;
    if (train_frequency) {
        c->intervals[c->next] = (uint32_t)delta;
        c->next = (c->next + 1) % P4_INTERVALS;
        if (c->count < P4_INTERVALS) ++c->count;
        if (c->samples < UINT32_MAX) ++c->samples;
        if (!c->servo_valid) {
            c->servo_period_ns = (uint32_t)delta; c->period_rate = 0; c->servo_valid = true;
            c->alpha_remainder=c->beta_remainder=0;
        }
        else {
            int64_t prediction = (int64_t)c->servo_period_ns + c->period_rate;
            c->innovation_ns = (int64_t)delta - prediction;
            /* Carry division remainders. Discarding them gives the integer
             * servo a dead band for small persistent innovations. Gains stay
             * 1/8 and 1/64; sub-nanosecond updates accumulate without bias. */
            int64_t beta=c->innovation_ns+c->beta_remainder;
            c->period_rate += beta / (1LL<<P4_AB_BETA_SHIFT);
            c->beta_remainder=beta % (1LL<<P4_AB_BETA_SHIFT);
            if (c->period_rate > 200000) c->period_rate = 200000;
            if (c->period_rate < -200000) c->period_rate = -200000;
            int64_t alpha=c->innovation_ns+c->alpha_remainder;
            prediction += alpha / (1LL<<P4_AB_ALPHA_SHIFT);
            c->alpha_remainder=alpha % (1LL<<P4_AB_ALPHA_SHIFT);
            if (prediction < 995000000) prediction = 995000000;
            if (prediction > 1005000000) prediction = 1005000000;
            c->servo_period_ns = (uint32_t)prediction;
        }
    } else if (!good && c->edge_ns) {
        ++c->generation;
        c->count = c->next = c->samples = 0; c->servo_valid = false;
        reset_association(c);
    }
    c->edge_ns = ns;
    bool dated = c->epoch_known && ns >= c->message_ns && ns - c->message_ns < 1500000000ULL;
    if (gnss_recovery_observe(&c->recovery, ns, good && dated)) {
        c->trusted_ns = ns; c->trusted_epoch_s = c->epoch_s;
        c->trusted_raw_ns=c->raw_edge_ns;
        c->trusted_qerr_ns=c->pulse.active?(int32_t)llround(c->pulse.qerr_ps*1e-3):0;
    } else if (!good) c->trusted_ns = 0;
    c->period_ns=c->servo_period_ns;
    if(c->recovery.locked && good && dated) {
        (void)p4_stability_observe(&c->stability,ns);
        p4_stability_status_t stability=p4_stability_status(&c->stability);
        if(train_frequency) {
            c->period_ns=p4_learning_observe(&c->learning,(uint32_t)delta,baseline_prediction,c->servo_period_ns);
            c->period_ns=p4_adaptive_observe(&c->adaptive,(uint32_t)delta,c->servo_period_ns,
                c->period_ns,c->learning.active,&stability);
        } else {
            p4_learning_reset(&c->learning);p4_adaptive_reset(&c->adaptive);
        }
        uint32_t phase_rejections=c->phase.rejected;
        p4_phase_observe(&c->phase,ns,c->period_ns);
        /* All frequency helpers share one total 2 ppm correction allowance. */
        int64_t departure=(int64_t)c->phase.period_ns-c->servo_period_ns;
        if(departure>2000)departure=2000;
        if(departure< -2000)departure=-2000;
        if((int64_t)c->phase.period_ns-c->servo_period_ns!=departure)
            c->phase.integral_ns=(double)((int64_t)c->servo_period_ns+departure-c->period_ns);
        c->period_ns=(uint32_t)((int64_t)c->servo_period_ns+departure);
        c->phase.period_ns=c->period_ns;
        p4_kalman_observe(&c->kalman, ns, c->phase.anchor_ns, c->phase.period_ns,
                          phase_rejections==c->phase.rejected);
    } else {
        p4_kalman_gap(&c->kalman);
        p4_learning_reset(&c->learning);
        p4_stability_reset(&c->stability);p4_adaptive_reset(&c->adaptive);p4_phase_reset(&c->phase);c->phase_previous_outlier=false;c->frequency_suspects=0;
    }
    return good;
}
static p4_sample_t clock_freshness(const p4_clock_t *c, uint64_t now) {
    return (p4_sample_t){
        .pps_present=timing_edge_fresh(now,c->raw_edge_ns,2500000000ULL),
        .message_fresh=timing_edge_fresh(now,c->message_ns,3000000000ULL),
    };
}
static p4_sample_t clock_sample(const p4_clock_t *c, uint64_t now, p4_sample_t s,
                                rtc_holdover_t *holdover, utc_continuity_t *continuity) {
    /* Freshness uses the physical capture, including an early (negative qErr)
     * pulse. Its signed UTC phase is applied separately so a corrected ideal
     * anchor in the near future cannot briefly demote an otherwise locked clock. */
    timing_observation_t o = {.now_ns = now, .pps_ns = s.message_fresh && c->trusted_ns ? c->trusted_raw_ns : 0,
        .pps_timeout_ns = 2500000000ULL, .pps_epoch_s = c->trusted_epoch_s,
        .pps_period_ns = c->period_ns};
    const p4_rtc_t *r = &c->rtc;
    o.rtc_valid=p4_rtc_qualified(r,now);o.rtc_edge_ns=r->edge_ns;o.rtc_timeout_ns=2500000000ULL;
    o.rtc_qualified_ns=r->reference_ns;o.rtc_epoch_s=r->epoch_s;o.rtc_phase_ns=r->fraction_ns;
    o.rtc_period_ns=r->period_ns;o.rtc_jitter_ns=r->alignment.jitter_ns+r->capture_bound_ns;
    o.rtc_reference_error_ns=r->reference_error_ns;
    o.rtc_fast_ppm=r->signal.valid ? r->signal.frequency_error_ppm : 0;
    o.rtc_uncertainty_ppm=r->signal.valid ? fmax(5.0,r->signal.uncertainty_ppm) : 5.0;
    o.coarse_valid=r->calendar_valid && timing_edge_fresh(now,r->calendar_ns,2500000000ULL);
    o.coarse_rtc=true;o.coarse_epoch_s=r->calendar_s;
    int64_t phase=c->trusted_qerr_ns;
    if(c->phase.active && c->phase.raw_ns==c->trusted_ns) {
        /* Physical PPS freshness is independent of an ideal filtered edge that
         * may lie slightly in the future. Convert local-counter phase to UTC. */
        int64_t local=c->trusted_raw_ns>=c->phase.anchor_ns ?
            (int64_t)(c->trusted_raw_ns-c->phase.anchor_ns) :
            -(int64_t)(c->phase.anchor_ns-c->trusted_raw_ns);
        phase=llround((double)local*1e9/c->period_ns);
    }
    s.time = timing_select_pps_phase(&o, holdover, continuity,phase);
    s.locked = s.time.valid && s.time.quality == SNTP_QUALITY_PPS;
    if (s.locked) {
        uint32_t center = c->count ? median(c->intervals, c->count) : c->period_ns;
        double square = 0;
        for (uint32_t i = 0; i < c->count; ++i) {
            double e = (double)c->intervals[i] - center; square += e * e;
        }
        s.uncertainty = ntp_pps_uncertainty(now - c->trusted_raw_ns, c->capture_bound_ns,
            c->count ? (uint64_t)sqrt(square / c->count) : 0,
            c->count ? mad(c, center) : 0, c->innovation_ns, c->samples, continuity->residual_ns);
        /* Neither learner nor adaptive filter reduces the baseline allowance. Account for
         * the exact served-period departure, including integer rounding. */
        uint64_t departure=(uint64_t)llabs((int64_t)c->period_ns-c->servo_period_ns);
        double error_rate=1e9*(double)departure/((double)c->period_ns*c->servo_period_ns);
        uint64_t extra=departure ? (uint64_t)ceil((double)(now-c->trusted_raw_ns)*error_rate)+1 : 0;
        s.uncertainty.growth_ns=ntp_saturating_add(s.uncertainty.growth_ns,extra);
        s.uncertainty.total_ns=ntp_saturating_add(s.uncertainty.total_ns,extra);
        s.uncertainty.frequency_uncertainty_ppm+=error_rate*1e6;
        if(c->phase.active) {
            uint64_t displacement=(uint64_t)ceil((double)llabs(c->phase.displacement_ns)*1e9/c->period_ns);
            s.uncertainty.phase_ns=ntp_saturating_add(s.uncertainty.phase_ns,displacement);
            s.uncertainty.total_ns=ntp_saturating_add(s.uncertainty.total_ns,displacement);
        }
    } else if (s.time.quality==SNTP_QUALITY_RTC_SQW) {
        s.uncertainty.age_ns=now>=r->reference_ns ? now-r->reference_ns : 0;
        s.uncertainty.frequency_uncertainty_ppm=holdover->frequency_uncertainty_ppm;
        s.uncertainty.total_ns=ntp_saturating_add(rtc_holdover_error_ns(holdover,now),
            (uint64_t)llabs(continuity->residual_ns));
    } else s.uncertainty.total_ns = UINT64_MAX;
    return s;
}
p4_sample_t p4_clock_sample(p4_clock_t *c, uint64_t now) {
    p4_sample_t s = clock_freshness(c,now);
    if((c->learning.samples || c->learning.active || c->stability.count || c->adaptive.have_prediction) &&
       ((now>=c->edge_ns && !s.pps_present) || (now>=c->message_ns && !s.message_fresh))) {
        p4_kalman_gap(&c->kalman);
        p4_learning_reset(&c->learning);c->period_ns=c->servo_period_ns;
        p4_stability_reset(&c->stability);p4_adaptive_reset(&c->adaptive);p4_phase_reset(&c->phase);c->phase_previous_outlier=false;c->frequency_suspects=0;
    }
    if (c->rtc.edge_ns && now>=c->rtc.edge_ns && !timing_edge_fresh(now,c->rtc.edge_ns,2500000000ULL))
        p4_rtc_invalidate(&c->rtc);
    return clock_sample(c,now,s,&c->holdover,&c->continuity);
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
p4_clock_view_t p4_clock_read_view(const p4_clock_t *c,uint64_t now) {
    rtc_holdover_t holdover = c->holdover;
    utc_continuity_t continuity = c->continuity;
    p4_clock_view_t v = {.sample=clock_sample(c,now,clock_freshness(c,now),&holdover,&continuity),
                         .now_ns=now,.generation=c->generation};
    v.utc_rate = continuity.initialized ? continuity.rate : 1.0;
    v.reference_s = v.sample.locked ? c->trusted_epoch_s : c->rtc.reference_s;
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
