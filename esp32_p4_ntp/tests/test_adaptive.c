#include "p4_clock.h"
#include <assert.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static p4_clock_t baseline_clock;
static p4_stability_t stability;
static p4_adaptive_t adaptive;
static void scenario(unsigned mode,unsigned seed) {
    p4_clock_init(&baseline_clock,1000);memset(&stability,0,sizeof(stability));p4_adaptive_reset(&adaptive);
    double true_edge=1e9,previous_capture=1e9,previous_base=1e9,previous_served=1e9;
    unsigned slow=0,fast=0;double sb=0,sa=0,tb=0,ta=0;unsigned scored=0;
    (void)p4_clock_pps(&baseline_clock,1000000000);p4_stability_observe(&stability,1000000000);
    for(unsigned n=1;n<=6000;++n) {
        double period=1000025000;
        if(mode==1)period+=10000*sin(n/100.0);
        if(mode==2 && n>=3000)period+=8000;
        seed=seed*1664525u+1013904223u;
        int jitter=(int)(seed%(mode==1?201:2001))-(mode==1?100:1000);
        true_edge+=period+(mode==3?jitter:0);uint64_t capture=(uint64_t)llround((true_edge+(mode==3?0:jitter))/100)*100;
        uint32_t measured=(uint32_t)(capture-(uint64_t)previous_capture);previous_capture=(double)capture;
        if(n>600) {
            sb+=pow(measured-previous_base,2);sa+=pow(measured-previous_served,2);
            tb+=pow(period-previous_base,2);ta+=pow(period-previous_served,2);++scored;
        }
        assert(p4_clock_pps(&baseline_clock,capture));assert(p4_stability_observe(&stability,capture));
        p4_stability_status_t stats=p4_stability_status(&stability);
        uint32_t base=baseline_clock.servo_period_ns;
        double old=adaptive.correction_ns;
        uint32_t served=p4_adaptive_observe(&adaptive,measured,base,base,false,&stats);
        assert(llabs((int64_t)served-base)<=500);
        if(adaptive.source==P4_ADAPT_SLOW||adaptive.source==P4_ADAPT_FAST)
            assert(fabs(adaptive.correction_ns-old)<=25.00001);
        if(n<159)assert(adaptive.source==P4_ADAPT_BASELINE);
        slow+=adaptive.source==P4_ADAPT_SLOW;fast+=adaptive.source==P4_ADAPT_FAST;
        previous_base=base;previous_served=served;
        if(mode==2 && n==3000)assert(adaptive.source==P4_ADAPT_BASELINE && adaptive.guard_rejections>0);
    }
    printf("Adaptive scenario %u: slow %u, fast %u; causal PPS RMS baseline %.3f vs selected %.3f ns; true period RMS %.3f vs %.3f ns\n",
        mode,slow,fast,sqrt(sb/scored),sqrt(sa/scored),sqrt(tb/scored),sqrt(ta/scored));
    p4_stability_status_t final=p4_stability_status(&stability);p4_adaptive_status_t as=p4_adaptive_status(&adaptive,&final);
    printf("  raw OADEV %.2f / %.2f / %.2f ppb; score base %.2f slow %.2f fast %.2f guards %u streaks %u/%u\n",final.adev_ppb[0],final.adev_ppb[1],final.adev_ppb[2],as.baseline_rmse_ns,as.slow_rmse_ns,as.fast_rmse_ns,as.guard_rejections,adaptive.streak[0],adaptive.streak[1]);
    if(mode==0)assert(sa<=sb*1.005 && ta<=tb*1.005);
    if(mode==3)assert(slow>100 && sa<sb && ta<tb);
    if(mode==1)assert(fast>100 && sa<sb && ta<tb);
    p4_stability_status_t stats=p4_stability_status(&stability);
    assert(p4_adaptive_observe(&adaptive,0,1000000000,1000000000,false,&stats)==1000000000);
    assert(!adaptive.have_prediction && adaptive.source==P4_ADAPT_BASELINE);
}
static void source_and_faults(void) {
    static p4_clock_t c;p4_clock_init(&c,1000);uint64_t edge=1000000000;
    uint32_t rng=17;int64_t previous_time=0;unsigned active=0;double true_edge=1e9;
    for(unsigned n=1;n<=2600;++n) {
        rng=rng*1664525u+1013904223u;true_edge+=1000025000+10000*sin(n/100.0);
        edge=(uint64_t)llround((true_edge+(int)(rng%201)-100)/100)*100;
        p4_clock_pps(&c,edge);assert(p4_clock_utc(&c,1795000000+n,edge+100000000));
        p4_sample_t sample=p4_clock_sample(&c,edge+500000000);
        if(sample.locked) {
            int64_t utc=sample.time.unix_sec*1000000000LL+(int64_t)(((uint64_t)sample.time.fraction*1000000000ULL)>>32);
            assert(utc>=previous_time);previous_time=utc;
            assert(sample.uncertainty.total_ns>=101000);
            assert(llabs((int64_t)c.period_ns-c.servo_period_ns)<=2000);
        }
        active+=c.adaptive.source==P4_ADAPT_SLOW || c.adaptive.source==P4_ADAPT_FAST;
    }
    assert(active>100);
    assert(c.stability.count>2000 && p4_stability_status(&c.stability).valid_mask==15);
    p4_clock_t lost=c;p4_clock_sample(&lost,edge+4000000000ULL);
    assert(!lost.stability.count && !lost.adaptive.have_prediction && lost.period_ns==lost.servo_period_ns);
    p4_clock_t fault=c;p4_clock_fault(&fault);
    assert(!fault.stability.count && !fault.adaptive.have_prediction);
    assert(p4_clock_utc(&c,c.epoch_s+86400,edge+110000000));
    assert(!c.stability.count && !c.adaptive.have_prediction);
}
static void better_learner_wins(void) {
    p4_clock_init(&baseline_clock,1000);memset(&stability,0,sizeof(stability));p4_adaptive_reset(&adaptive);
    uint64_t edge=1000000000;uint32_t rng=19;unsigned learning=0;
    for(unsigned n=0;n<3000;++n) {
        rng=rng*1664525u+1013904223u;uint32_t measured=1000025000+(int)(rng%2001)-1000;
        edge+=measured;p4_clock_pps(&baseline_clock,edge);p4_stability_observe(&stability,edge);
        p4_stability_status_t s=p4_stability_status(&stability);
        uint32_t result=p4_adaptive_observe(&adaptive,measured,baseline_clock.servo_period_ns,1000025000,true,&s);
        if(adaptive.source==P4_ADAPT_LEARNING){++learning;assert(result==1000025000);}
    }
    assert(learning>2800); /* no stacking, and an already better model keeps control */
    p4_stability_status_t empty={0};p4_adaptive_reset(&adaptive);
    for(unsigned n=0;n<1000;++n)assert(p4_adaptive_observe(&adaptive,1000000000,1000000000,1000000000,false,&empty)==1000000000);
    assert(adaptive.source==P4_ADAPT_BASELINE); /* no profile/no positive benefit */
}
int main(void) {
    for(unsigned seed=1;seed<=3;++seed)for(unsigned mode=0;mode<4;++mode)scenario(mode,seed*1234567);
    source_and_faults();better_learner_wins();
    puts("P4 adaptive filtering: causal gated selection, profile warmup, bounds/slew, step fallback, monotonic UTC, uncertainty floor, source/fault/epoch reset passed");
}
