#include "p4_clock.h"
#include "p4_capture.h"
#include <assert.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>

static void alignment(void) {
    p4_capture_alignment_t a={0};
    assert(p4_capture_align(&a,1000,910,1020,100));
    assert(a.origin_ns==10000 && a.bound_ns==1200);
    assert(p4_capture_align(&a,2000,1901,2002,100));
    assert(a.origin_ns==10000 && a.bound_ns==300);
    assert(p4_capture_align(&a,3000,2905,3020,100));
    assert(a.origin_ns==10000 && a.bound_ns==300 && a.samples==3);
    assert(!p4_capture_align(&a,100,10,99,100));
    assert(!p4_capture_align(&a,100,110,101,100));
    assert(!p4_capture_align(&a,100,10,1101,100));
    assert(!p4_capture_align(&a,UINT64_MAX-10,10,UINT64_MAX,100));
}
static ubx_tim_tp_t pulse(int64_t epoch,int32_t qerr) {
    int64_t gps=epoch-315964800;
    return (ubx_tim_tp_t){.week=(uint16_t)(gps/604800),.tow_ms=(uint32_t)(gps%604800)*1000,
        .q_err=qerr,.flags=3,.ref_info=0x3f};
}
static void quantization(void) {
    p4_clock_t c;p4_clock_init(&c,1000);
    const int64_t epoch=1795000000;
    for(unsigned i=1;i<=16;++i) {
        uint64_t edge=(uint64_t)i*1000000000;
        p4_clock_pps(&c,edge);assert(p4_clock_utc(&c,epoch+i,edge+100000000));
    }
    assert(p4_clock_sample(&c,16100000000ULL).locked);
    ubx_tim_tp_t p=pulse(epoch+17,100000); /* physical edge is 100 ns late */
    assert(p4_clock_tim_tp(&c,&p,16500000000ULL));
    assert(p4_clock_pps(&c,17000000100ULL));
    assert(c.edge_ns==17000000000ULL && c.pulse.active && c.pulse.applied==1);
    assert(c.pulse.applied_ns==100 && c.last_interval_ns==1000000000);
    p4_sample_t late=p4_clock_sample(&c,17000000100ULL);
    int64_t late_utc=late.time.unix_sec*1000000000LL+(int64_t)(((uint64_t)late.time.fraction*1000000000ULL)>>32);
    assert(late.locked && llabs(late_utc-((epoch+17)*1000000000LL+100))<=1);
    assert(p4_clock_utc(&c,epoch+17,17100000000ULL));
    p=pulse(epoch+18,-100000);assert(p4_clock_tim_tp(&c,&p,17500000000ULL));
    assert(p4_clock_pps(&c,17999999900ULL));
    assert(c.edge_ns==18000000000ULL && c.pulse.applied_ns==-100 && c.pulse.applied==2);
    /* The physical edge is early: its ideal corrected anchor is still in the
     * future. Preserve GPS stratum and finite uncertainty at that exact edge. */
    p4_sample_t early=p4_clock_sample(&c,17999999900ULL);
    assert(early.locked && early.pps_present && early.uncertainty.total_ns<1000000);
    int64_t early_utc=early.time.unix_sec*1000000000LL+(int64_t)(((uint64_t)early.time.fraction*1000000000ULL)>>32);
    assert(llabs(early_utc-((epoch+18)*1000000000LL-100))<=1);
    assert(p4_clock_sample(&c,18000000000ULL).locked);
    assert(p4_clock_utc(&c,epoch+18,18100000000ULL));
    /* Duplicate past epoch, next-edge data delayed past its capture, stale
     * forecasts, unknown UTC, GNSS timescales, unlock and invalid qErr fail closed. */
    assert(p4_clock_tim_tp(&c,&p,18500000000ULL));
    assert(p4_clock_pps(&c,19000000000ULL));assert(!c.pulse.active);
    assert(p4_clock_utc(&c,epoch+19,19100000000ULL));
    p=pulse(epoch+20,100000);assert(p4_clock_tim_tp(&c,&p,20100000000ULL));
    assert(p4_clock_pps(&c,20000000000ULL));assert(!c.pulse.active);
    assert(p4_clock_utc(&c,epoch+20,20100000000ULL));
    p=pulse(epoch+21,100000);assert(p4_clock_tim_tp(&c,&p,19000000000ULL));
    assert(p4_clock_pps(&c,21000000000ULL));assert(!c.pulse.active);
    for(unsigned flag=0;flag<6;++flag) {
        p=pulse(epoch+22,100000);
        if(flag==0)p.flags|=16;
        if(flag==1)p.flags|=32;
        if(flag==2)p.flags&=~1u;
        if(flag==3)p.flags&=~2u;
        if(flag==4)p.ref_info=15;
        if(flag==5)p.tow_sub_ms=1;
        uint32_t unavailable=c.pulse.unavailable,rejected=c.pulse.rejected;
        assert(!p4_clock_tim_tp(&c,&p,21500000000ULL) && !c.pulse.pending);
        if(flag==0)assert(c.pulse.unavailable==unavailable+1 && c.pulse.rejected==rejected);
        else assert(c.pulse.rejected==rejected+1);
    }
    p=pulse(epoch+22,0);p.ref_info=0x8f; /* documented UTC(NPLI), also valid */
    assert(p4_clock_tim_tp(&c,&p,21500000000ULL));
    p.ref_info=0xff;assert(!p4_clock_tim_tp(&c,&p,21500000000ULL));
    p=pulse(epoch+22,1000001);assert(!p4_clock_tim_tp(&c,&p,21500000000ULL));
    p=pulse(epoch+22,0);p.tow_ms=604800000;assert(!p4_clock_tim_tp(&c,&p,21500000000ULL));
    p=pulse(epoch+22,0);assert(p4_clock_tim_tp(&c,&p,21500000000ULL));
    p4_clock_fault(&c);assert(!c.pulse.pending && !c.pulse.active);
    assert(!p4_clock_pps(&c,22000000000ULL));assert(!c.pulse.active);
    /* UTC week rollover is associated by full epoch, never by arrival order. */
    p=pulse(315964800LL+2447LL*604800,123000);
    c.epoch_known=true;c.epoch_s=315964800LL+2447LL*604800-1;
    c.message_ns=22100000000ULL;c.recovery.locked=true;
    assert(p4_clock_tim_tp(&c,&p,22500000000ULL));
    (void)p4_clock_pps(&c,23000000123ULL);assert(c.pulse.active && c.edge_ns==23000000000ULL);
}
typedef struct {int64_t period,rate;} legacy_t;
static int64_t legacy_forecast(legacy_t *s){return s->period+s->rate;}
static void legacy_update(legacy_t *s,uint32_t measured) {
    int64_t p=legacy_forecast(s),e=(int64_t)measured-p;
    s->rate+=e/64;s->period=p+e/8;
}
static void servo(void) {
    double total_old=0,total_new=0;
    for(unsigned scenario=0;scenario<4;++scenario) {
        p4_clock_t c;p4_clock_init(&c,1000);legacy_t old={1000000000,0};
        double true_edge=1e9,old_error=0,new_error=0;
        uint64_t edge=1000000000;uint32_t rng=12345+scenario;
        (void)p4_clock_pps(&c,edge);
        assert(p4_clock_utc(&c,1795000000,edge+100000000));
        for(unsigned i=1;i<=36000;++i) {
            /* ten hours per scenario: stationary, slow ramp, thermal cycle,
             * and a frequency step. Captures quantize to the P4's 100 ns tick. */
            double period=999972330.0;
            if(scenario==1)period+=0.02*i;
            if(scenario==2)period+=300*sin(i/1200.0);
            if(scenario==3 && i>=18000)period+=1000;
            rng=rng*1664525u+1013904223u;
            double jitter=((int)(rng%201)-100);
            true_edge+=period;
            uint64_t next=(uint64_t)llround((true_edge+jitter)/100.0)*100;
            uint32_t measured=(uint32_t)(next-edge);edge=next;
            if(i>1000 && !(scenario==3 && i<18200 && i>=18000)) {
                double eold=legacy_forecast(&old)-period;
                double enew=(int64_t)c.frequency_period_ns-period;
                old_error+=eold*eold;new_error+=enew*enew;
            }
            legacy_update(&old,measured);assert(p4_clock_pps(&c,next));
            assert(p4_clock_utc(&c,1795000000+i,next+100000000));
        }
        printf("10h servo scenario %u: forecast RMSE legacy %.3f ns, regression %.3f ns\n",
            scenario,sqrt(old_error/35000),sqrt(new_error/35000));
        total_old+=old_error;total_new+=new_error;
    }
    assert(total_new<total_old);
}
int main(void){alignment();quantization();servo();puts("P4 precision: timer calibration, signed/matched/valid/one-use qErr, rollover, fault reset and 40h servo comparison passed");}
