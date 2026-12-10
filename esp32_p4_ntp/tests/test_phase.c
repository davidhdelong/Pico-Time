#include "p4_clock.h"
#include <assert.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
static uint32_t random_state=1234;
static int noise(void){random_state=random_state*1664525u+1013904223u;return (int)(random_state>>16)%401-200;}
static void integrated_noise(unsigned seed,double drift) {
 static p4_clock_t c;static p4_stability_t raw;
 p4_clock_init(&c,1200);raw=(p4_stability_t){0};random_state=seed;
 double raw_sq=0,filtered_sq=0,truth=1e9;unsigned n=0;
 for(unsigned i=1;i<=6000;++i){
  truth+=999975000+drift*sin(i/500.0);
  int e=noise();uint64_t edge=(uint64_t)llround(truth+e);
  p4_clock_pps(&c,edge);assert(p4_clock_utc(&c,1795000000+i,edge+100000000));
  if(c.recovery.locked)p4_stability_observe(&raw,edge);
  if(i>200){double err=(double)c.phase.anchor_ns-truth;
   raw_sq+=(double)e*e;filtered_sq+=err*err;++n;}
 }
 printf("Integrated clock seed %u drift %.0f: raw phase %.3f ns, filtered phase %.3f ns RMS\n",seed,drift,sqrt(raw_sq/n),sqrt(filtered_sq/n));
 assert(filtered_sq<raw_sq);
 p4_stability_status_t a=p4_stability_status(&raw),b=p4_stability_status(&c.stability);
 for(unsigned i=0;i<4;++i){assert(a.terms[i]==b.terms[i]);assert(a.adev_ppb[i]==b.adev_ppb[i]);}
 assert(c.phase.reacquisitions==0);
}
static void reference_changes(void) {
 static p4_clock_t c;p4_clock_init(&c,1200);
 int64_t last=0;unsigned rejected=0;
 for(unsigned i=1;i<=800;++i){
  int64_t step=(i==400?10000:0)+(i>=500?10000:0)-(i>=650?20000:0);
  uint64_t edge=(uint64_t)((int64_t)i*1000000000LL+step);
  p4_clock_pps(&c,edge);assert(p4_clock_utc(&c,1795000000+i,edge+100000000));
  p4_sample_t sample=p4_clock_sample(&c,edge+500000000);
  if(sample.locked){int64_t t=sample.time.unix_sec*1000000000LL+(int64_t)((double)sample.time.fraction*1e9/4294967296.0);assert(t>last);last=t;}
  if(i==400){assert(c.phase.displacement_ns==10000);assert(c.frequency_period_ns==1000000000);rejected=c.phase.rejected;}
  if(i==410){assert(c.phase.rejected==rejected);assert(c.phase.reacquisitions==0);assert(llabs((int64_t)c.phase.anchor_ns-(int64_t)i*1000000000LL)<10);}
 }
 assert(c.phase.reacquisitions==2);
 assert(llabs(c.phase.displacement_ns)<10);
}
static void oscillator_step(void) {
 static p4_clock_t c;p4_clock_init(&c,1200);uint64_t edge=1000000000;
 for(unsigned i=1;i<=1200;++i){edge+=i>=400?1000010000:1000000000;
  p4_clock_pps(&c,edge);assert(p4_clock_utc(&c,1795000000+i,edge+100000000));}
 assert(c.recovery.locked && llabs((int64_t)c.frequency_period_ns-1000010000)<10);
 assert(llabs(c.phase.displacement_ns)<10);
}
static void regression_rate_change(void) {
 const uint32_t period=999975000;
 uint64_t edge=1000000000000000000ULL;
 p4_regression_t r={0};
 for(unsigned i=0;i<180;++i){
  edge+=period+(i>=90?400:0);
  bool ready=p4_regression_observe(&r,edge);
  assert(ready==(i+1>=P4_REGRESSION_MIN_EDGES));
  if(i==89)assert(r.period_ns==period && r.count==P4_REGRESSION_WINDOW);
 }
 assert(r.prunes>0 && r.count==P4_REGRESSION_WINDOW && r.period_ns==period+400);
 assert(r.rate_sigma_ppb>0 && r.rate_sigma_ppb<1);
 assert(!p4_regression_observe(&r,edge+2ULL*period));
 assert(r.count==1 && !r.ready);
}
static void brief_label_gap_and_extra_edge(void) {
 static p4_clock_t c;
 const uint64_t second = 1000000000ULL;
 p4_clock_init(&c, 500);
 for (unsigned i = 1; i <= 80; ++i) {
  p4_clock_pps(&c, i * second);
  assert(p4_clock_utc(&c, 1795000000 + i, i * second + 75000000));
 }
 assert(c.regression.ready && c.recovery.locked);
 unsigned resets = c.stability.resets;
 unsigned count = c.stability.count;
 assert(!p4_clock_pps(&c, 80 * second + 950000000));
 assert(c.raw_edge_ns == 80 * second && c.regression.ready && c.stability.count == count);
 assert(p4_clock_pps(&c, 81 * second)); /* The genuine pulse is still accepted. */
 unsigned phase_generation = c.phase_generation;
 uint32_t published_period = c.period_ns;
 assert(p4_clock_pps(&c, 82 * second)); /* No UTC label for pulse 81. */
 assert(!c.recovery.locked && c.association_stale_pps == 1);
 assert(c.stability.resets == resets && c.stability.count == count + 2 && c.regression.ready);
 assert(c.trusted_raw_ns == 81 * second && c.period_ns == published_period);
 assert(p4_clock_read_view(&c, 82 * second + 50000000).sample.locked);
 for (unsigned i = 82; i <= 87; ++i) {
  assert(p4_clock_utc(&c, 1795000000 + i, i * second + 75000000));
  assert(p4_clock_pps(&c, (i + 1) * second));
 }
 assert(c.recovery.locked && c.regression.ready && c.stability.resets == resets);
 assert(c.phase_generation > phase_generation);
}

int main(void){
 brief_label_gap_and_extra_edge();
 regression_rate_change();
 oscillator_step();
 reference_changes();
 for(unsigned seed=1;seed<=3;++seed){integrated_noise(seed,0);integrated_noise(seed,1000);}
 p4_phase_t p={0};double raw_square=0,filtered_square=0;
 for(unsigned i=1;i<=6000;++i){uint64_t ideal=(uint64_t)i*999975000ULL;
  int e=noise();uint64_t edge=(uint64_t)((int64_t)ideal+e);
  p4_phase_observe(&p,edge,999975000);
  if(i>100){raw_square+=(double)e*e;double f=(double)((int64_t)p.anchor_ns-(int64_t)ideal);filtered_square+=f*f;}
 }
 printf("Known-truth white-phase RMS: raw %.3f ns, filtered %.3f ns\n",sqrt(raw_square/5900),sqrt(filtered_square/5900));
 assert(filtered_square<raw_square*0.3);
 assert(fabs(p.integral_ns)<=500);
 uint64_t predicted=p.anchor_ns+p.period_ns;
 p4_phase_observe(&p,p.raw_ns+999975000+10000,999975000);
 assert(p.anchor_ns==predicted && p.rejected==1);
 /* Return after isolated spike, then a persistent phase step. */
 uint64_t ideal=6002ULL*999975000;
 p4_phase_observe(&p,ideal,999975000);assert(p.suspects==0);
 for(unsigned i=6003;i<6006;++i)p4_phase_observe(&p,(uint64_t)i*999975000+10000,999975000);
 assert(p.reacquisitions==1 && p.displacement_ns==0);
 p4_phase_observe(&p,p.raw_ns+3000000000ULL,999975000);
 assert(p.samples==1 && p.integral_ns==0 && p.resets==1);
 /* Full clock integration: causality, real uncertainty, raw Allan, resets. */
 static p4_clock_t c;p4_clock_init(&c,1200);
 uint64_t last=0;
 for(unsigned i=1;i<=1000;++i){uint64_t edge=(uint64_t)((int64_t)i*999975000LL+noise());
  p4_clock_pps(&c,edge);assert(p4_clock_utc(&c,1795000000+i,edge+100000000));
  p4_sample_t s=p4_clock_sample(&c,edge+500000000);
  uint64_t utc=(uint64_t)s.time.unix_sec*1000000000ULL+(uint64_t)((double)s.time.fraction*1e9/4294967296.0);
  if(s.locked){assert(utc>last);assert(s.uncertainty.total_ns>=100000);last=utc;}
  assert(llabs((int64_t)c.period_ns-c.frequency_period_ns)<=2000);
 }
 assert(c.phase.active && c.stability.count>900 && c.regression.ready);
 p4_clock_sample(&c,c.raw_edge_ns+4000000000ULL);assert(!c.phase.active && !c.regression.ready);
 p4_clock_fault(&c);assert(!c.phase.active && !c.regression.ready);
 puts("P4 phase noise, outlier, reference step, gap, monotonicity and uncertainty tests passed");
}
