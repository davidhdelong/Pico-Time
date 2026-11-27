#include "p4_phase.h"
#include <math.h>
#include <stdlib.h>
#include <string.h>
static double limit(double x,double b){return fmax(-b,fmin(b,x));}
void p4_phase_reset(p4_phase_t *p) {
    uint32_t resets=p->resets+1,rejected=p->rejected,reacquired=p->reacquisitions;
    memset(p,0,sizeof(*p));p->resets=resets;p->rejected=rejected;p->reacquisitions=reacquired;
}
void p4_phase_observe(p4_phase_t *p,uint64_t edge,uint32_t frequency_period) {
    if(!edge || frequency_period<995000000u || frequency_period>1005000000u) {
        p4_phase_reset(p);return;
    }
    if(p->active && (edge<=p->raw_ns || edge-p->raw_ns<995000000ULL || edge-p->raw_ns>1005000000ULL))
        p4_phase_reset(p);
    if(!p->active) {
        p->anchor_ns=p->raw_ns=edge;p->period_ns=frequency_period;p->active=true;p->samples=1;return;
    }
    /* Use the period saved on the PREVIOUS observation, never this sample's
     * trained frequency estimate, to predict and score the current phase. */
    uint64_t predicted=p->anchor_ns+p->period_ns;
    p->residual_ns=edge>=predicted?(int64_t)(edge-predicted):-(int64_t)(predicted-edge);
    double correction=0;
    if(llabs(p->residual_ns)>2000) {
        ++p->rejected;
        if(p->suspects && llabs(p->residual_ns-p->suspect_ns)<=1000)++p->suspects;
        else p->suspects=1;
        p->suspect_ns=p->residual_ns;
        /* Three consistent outliers establish a real reference movement.
         * Existing UTC continuity slews any resulting backwards correction. */
        if(p->suspects>=3) {
            predicted=edge;p->integral_ns=p->fractional_ns=0;p->suspects=0;
            ++p->reacquisitions;
        }
    } else {
        p->suspects=0;
        /* ~16-second proportional phase smoothing, bounded PI frequency trim.
         * Fractional state avoids integer dead bands at small innovations. */
        p->integral_ns=limit(p->integral_ns+limit(p->residual_ns/256.0,25),500);
        correction=limit(p->residual_ns/16.0,250);
    }
    double update=correction+(p->suspects?0:p->fractional_ns);
    int64_t whole=llround(update);if(!p->suspects)p->fractional_ns=update-whole;
    p->anchor_ns=whole>=0?predicted+(uint64_t)whole:predicted-(uint64_t)-whole;
    p->raw_ns=edge;
    p->displacement_ns=edge>=p->anchor_ns?(int64_t)(edge-p->anchor_ns):-(int64_t)(p->anchor_ns-edge);
    p->period_ns=(uint32_t)((int64_t)frequency_period+llround(p->integral_ns));
    if(p->samples<UINT32_MAX)++p->samples;
}
