#include "p4_stability.h"
#include <limits.h>
#include <math.h>

const uint32_t p4_stability_tau_s[P4_STABILITY_TAUS]={1,10,100,1000};
void p4_stability_reset(p4_stability_t *s) {
    bool populated=s->count!=0;
    s->current_phase=0;s->last_edge_ns=0;s->observations=0;s->count=s->next=0;
    for(unsigned i=0;i<P4_STABILITY_TAUS;++i)s->squares[i]=s->compensation[i]=0;
    if(populated&&s->resets<UINT32_MAX)++s->resets;
}
static void add(p4_stability_t *s,unsigned i,double value) {
    /* Compensated signed updates bound cancellation as the window rolls. */
    double adjusted=value-s->compensation[i],sum=s->squares[i]+adjusted;
    s->compensation[i]=(sum-s->squares[i])-adjusted;s->squares[i]=sum;
}
static double second(int64_t a,int64_t b,int64_t c) {
    /* Differences stay small even after many days of phase accumulation. */
    double d=(double)((a-b)-(b-c));return d*d;
}
bool p4_stability_observe(p4_stability_t *s,uint64_t edge) {
    if(!edge){p4_stability_reset(s);return false;}
    bool continuous=!s->last_edge_ns || (edge>s->last_edge_ns &&
        edge-s->last_edge_ns>=995000000ULL && edge-s->last_edge_ns<=1005000000ULL);
    if(!continuous)p4_stability_reset(s);
    if(s->last_edge_ns) {
        int64_t delta=(int64_t)(edge-s->last_edge_ns)-1000000000LL;
        if(s->current_phase>INT64_MAX-10000000 || s->current_phase<INT64_MIN+10000000)
            p4_stability_reset(s);
        else s->current_phase+=delta;
    }
    /* Remove the first triple of the previous full window before overwriting
     * its first point, then add the triple ending at this observation. */
    for(unsigned i=0;i<P4_STABILITY_TAUS;++i) {
        unsigned m=p4_stability_tau_s[i];
        if(s->count==P4_STABILITY_POINTS) {
            int64_t a=s->phase[s->next],b=s->phase[(s->next+m)%P4_STABILITY_POINTS];
            int64_t c=s->phase[(s->next+2*m)%P4_STABILITY_POINTS];
            add(s,i,-second(c,b,a));
        }
        if(s->count>=2*m) {
            int64_t b=s->phase[(s->next+P4_STABILITY_POINTS-m)%P4_STABILITY_POINTS];
            int64_t a=s->phase[(s->next+P4_STABILITY_POINTS-2*m)%P4_STABILITY_POINTS];
            add(s,i,second(s->current_phase,b,a));
        }
    }
    s->phase[s->next]=s->current_phase;s->next=(s->next+1)%P4_STABILITY_POINTS;
    if(s->count<P4_STABILITY_POINTS)++s->count;
    if(s->observations<UINT64_MAX)++s->observations;
    s->last_edge_ns=edge;return continuous;
}
p4_stability_status_t p4_stability_status(const p4_stability_t *s) {
    p4_stability_status_t out={.window_s=s->count?s->count-1:0,
        .observed_s=s->observations?s->observations-1:0,.resets=s->resets};
    for(unsigned i=0;i<P4_STABILITY_TAUS;++i) {
        unsigned m=p4_stability_tau_s[i];
        unsigned terms=s->count>2*m?s->count-2*m:0;out.terms[i]=terms;
        /* SP1065 overlapping AVAR from phase. Phase is ns, so multiplying
         * dimensionless ADEV by 1e9 (ppb) cancels the ns conversion. */
        if(terms>=P4_STABILITY_MIN_TERMS && isfinite(s->squares[i])) {
            out.adev_ppb[i]=sqrt(fmax(0,s->squares[i])/(2.0*terms))/m;
            if(isfinite(out.adev_ppb[i]))out.valid_mask|=1u<<i;
        }
    }
    return out;
}
