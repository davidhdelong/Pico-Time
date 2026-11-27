#include "p4_stability.h"
#include <assert.h>
#include <math.h>
#include <stdio.h>
#include <stdint.h>
#include <string.h>

static double reference(const int64_t *phase,unsigned n,unsigned tau) {
    double sum=0;
    for(unsigned i=0;i+2*tau<n;++i) {
        double d=(double)(phase[i+2*tau]-phase[i+tau])-(double)(phase[i+tau]-phase[i]);sum+=d*d;
    }
    return sqrt(sum/(2*(n-2*tau)))/tau;
}
static p4_stability_t clock_stats;
static int64_t phases[12000];
static void offline_comparison(void) {
    memset(&clock_stats,0,sizeof(clock_stats));uint64_t edge=1000000000;
    uint32_t random=1701;int64_t phase=0;
    for(unsigned n=0;n<12000;++n) {
        if(n) {
            random=random*1664525u+1013904223u;
            int64_t interval=-27700+(int)(random%201)-100+(int)(n/300);
            edge+=(uint64_t)(1000000000+interval);phase+=interval;
        }
        phases[n]=phase;assert(p4_stability_observe(&clock_stats,edge));
        if(n>2500&&n%97==0) {
            p4_stability_status_t s=p4_stability_status(&clock_stats);
            unsigned points=n+1<P4_STABILITY_POINTS?n+1:P4_STABILITY_POINTS;
            for(unsigned t=0;t<P4_STABILITY_TAUS;++t) {
                unsigned tau=p4_stability_tau_s[t];double expected=reference(phases+n+1-points,points,tau);
                assert(s.terms[t]==points-2*tau && (s.valid_mask&(1u<<t)));
                assert(fabs(s.adev_ppb[t]-expected)<1e-7*fmax(1,expected));
            }
        }
    }
    p4_stability_status_t s=p4_stability_status(&clock_stats);
    assert(s.window_s==4096 && s.observed_s==11999);
    /* Gaps, reversal and invalid timestamps do not join disjoint GPS runs. */
    assert(!p4_stability_observe(&clock_stats,edge+2000000000ULL));
    assert(clock_stats.count==1 && !p4_stability_status(&clock_stats).valid_mask);
    assert(!p4_stability_observe(&clock_stats,edge));assert(clock_stats.count==1);
    assert(!p4_stability_observe(&clock_stats,0));assert(clock_stats.count==0);
}
static void known_vectors(void) {
    for(unsigned type=0;type<3;++type) {
        memset(&clock_stats,0,sizeof(clock_stats));uint64_t edge=1000000000;
        for(unsigned n=0;n<4500;++n) {
            /* constant offset -> zero; alternating phase +/-50 ns -> sqrt(8)*50
             * at tau=1, zero at even taus; linear frequency drift -> a*tau/sqrt2. */
            int64_t phase=type==0?-27700LL*n:type==1?(n&1?50:-50):2LL*n*n;
            uint64_t next=edge+(uint64_t)n*1000000000+(uint64_t)phase;
            assert(p4_stability_observe(&clock_stats,next));
        }
        p4_stability_status_t s=p4_stability_status(&clock_stats);
        for(unsigned i=0;i<4;++i) {
            double expected=type==0?0:type==1?(i?0:sqrt(8)*50):sqrt(2)*2*p4_stability_tau_s[i];
            assert(fabs(s.adev_ppb[i]-expected)<1e-8*fmax(1,expected));
        }
    }
    memset(&clock_stats,0,sizeof(clock_stats));
    for(unsigned n=0;n<33;++n)assert(p4_stability_observe(&clock_stats,1000000000ULL*(n+1)));
    assert(!(p4_stability_status(&clock_stats).valid_mask&1));
    assert(p4_stability_observe(&clock_stats,34000000000ULL));
    assert(p4_stability_status(&clock_stats).valid_mask==1);
}
int main(void){known_vectors();offline_comparison();puts("P4 stability: analytic OADEV vectors, independent offline sums, 4097-point wrap, warmup, gaps/reversal/zero and frequency-offset cancellation passed");}
