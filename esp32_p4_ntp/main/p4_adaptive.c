#include "p4_adaptive.h"
#include <math.h>
#include <string.h>

void p4_adaptive_reset(p4_adaptive_t *a){memset(a,0,sizeof(*a));}
static double clamp(double value,double limit){return fmax(-limit,fmin(limit,value));}
static bool plausible(double p){return isfinite(p)&&p>=995000000&&p<=1005000000;}
static void update(p4_shadow_servo_t *s,uint32_t measured,unsigned alpha,unsigned beta) {
    if(!s->valid){s->period_ns=measured;s->rate_ns=0;s->valid=true;return;}
    double prediction=s->period_ns+s->rate_ns,innovation=measured-prediction;
    s->rate_ns=clamp(s->rate_ns+innovation/beta,200000);
    s->period_ns=fmax(995000000,fmin(1005000000,prediction+innovation/alpha));
}
static void clear_scores(p4_adaptive_t *a) {
    a->count=a->next=0;a->streak[0]=a->streak[1]=0;
    for(unsigned i=0;i<4;++i)a->sums[i]=0;
    a->correction_ns=0;a->source=P4_ADAPT_BASELINE;
}
uint32_t p4_adaptive_observe(p4_adaptive_t *a,uint32_t measured,uint32_t baseline,
    uint32_t learned,bool learning_active,const p4_stability_status_t *s) {
    if(!plausible(measured)||!plausible(baseline)||!plausible(learned)) {
        p4_adaptive_reset(a);return baseline;
    }
    bool shock=false;
    if(a->have_prediction) {
        double e[4]={measured-a->previous_baseline,measured-a->previous_learning,
            measured-a->shadow_period[0],measured-a->shadow_period[1]};
        double threshold=fmax(2000,a->count?6*sqrt(fmax(0,a->sums[0])/a->count):0);
        shock=fabs(e[0])>threshold;
        for(unsigned i=0;i<4;++i)shock|=!isfinite(e[i]);
        if(shock){++a->guard_rejections;clear_scores(a);}
        else {
            for(unsigned i=0;i<4;++i) {
                if(a->count==P4_ADAPT_WINDOW)a->sums[i]-=a->errors[i][a->next];
                a->errors[i][a->next]=e[i]*e[i];a->sums[i]+=e[i]*e[i];
                if(a->sums[i]<0)a->sums[i]=0;
            }
            if(a->count<P4_ADAPT_WINDOW)++a->count;
            a->next=(a->next+1)%P4_ADAPT_WINDOW;
        }
    }
    if(shock)for(unsigned i=0;i<2;++i)a->filter[i].valid=false;
    update(&a->filter[0],measured,16,256); /* slower: less measurement noise */
    update(&a->filter[1],measured,4,16);   /* faster: follows changing rate */
    for(unsigned i=0;i<2;++i) {
        double target=clamp(a->filter[i].period_ns-baseline,P4_ADAPT_MAX_NS);
        a->shadow_correction[i]+=clamp(target-a->shadow_correction[i],P4_ADAPT_SLEW_NS);
        a->shadow_period[i]=baseline+round(a->shadow_correction[i]);
    }
    bool profile=(s->valid_mask&3u)==3u && s->terms[1]>=64;
    bool noise=profile&&s->adev_ppb[0]>2*s->adev_ppb[1];
    bool drift=profile&&(s->adev_ppb[1]>1.5*s->adev_ppb[0] ||
        ((s->valid_mask&4u)&&s->terms[2]>=64&&s->adev_ppb[2]>1.5*s->adev_ppb[1]));
    int chosen=-1;
    for(unsigned i=0;i<2;++i) {
        bool eligible=(i?drift:noise)&&!shock&&a->count==P4_ADAPT_WINDOW&&a->sums[0]>0&&
            a->sums[i+2]<0.95*a->sums[0] &&
            (!learning_active || (a->sums[1]>0&&a->sums[i+2]<0.95*a->sums[1]));
        a->streak[i]=eligible?(a->streak[i]<32?a->streak[i]+1:32):0;
        if(a->streak[i]>=32 && (chosen<0||a->sums[i+2]<a->sums[(unsigned)chosen+2]))chosen=(int)i;
    }
    p4_frequency_source_t source=chosen<0?(learning_active?P4_ADAPT_LEARNING:P4_ADAPT_BASELINE):
        (chosen==0?P4_ADAPT_SLOW:P4_ADAPT_FAST);
    if(source!=a->source){++a->switches;a->source=source;}
    uint32_t result=learned;
    if(chosen>=0) {
        double target=a->shadow_correction[(unsigned)chosen];
        a->correction_ns+=clamp(target-a->correction_ns,P4_ADAPT_SLEW_NS);
        int64_t corrected=(int64_t)baseline+llround(a->correction_ns);
        result=corrected>=995000000&&corrected<=1005000000?(uint32_t)corrected:baseline;
    } else a->correction_ns=0;
    a->previous_baseline=baseline;a->previous_learning=learned;a->have_prediction=true;
    return result;
}
p4_adaptive_status_t p4_adaptive_status(const p4_adaptive_t *a,const p4_stability_status_t *s) {
    return (p4_adaptive_status_t){.baseline_rmse_ns=a->count?sqrt(fmax(0,a->sums[0])/a->count):0,
        .learning_rmse_ns=a->count?sqrt(fmax(0,a->sums[1])/a->count):0,
        .slow_rmse_ns=a->count?sqrt(fmax(0,a->sums[2])/a->count):0,
        .fast_rmse_ns=a->count?sqrt(fmax(0,a->sums[3])/a->count):0,
        .correction_ns=a->correction_ns,.samples=a->count,.guard_rejections=a->guard_rejections,
        .switches=a->switches,.noise_profile_valid=(s->valid_mask&3u)==3u&&s->terms[1]>=64,.source=a->source};
}
const char *p4_frequency_source_name(p4_frequency_source_t s) {
    switch(s){case P4_ADAPT_SLOW:return "ADAPTIVE_SLOW";case P4_ADAPT_FAST:return "ADAPTIVE_FAST";
        case P4_ADAPT_LEARNING:return "LEARNING";default:return "BASELINE";}
}
