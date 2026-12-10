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
  if(i==400){assert(c.phase.displacement_ns==10000);assert(c.servo_period_ns==1000000000);rejected=c.phase.rejected;}
  if(i==410){assert(c.phase.rejected==rejected);assert(c.phase.reacquisitions==0);assert(llabs((int64_t)c.phase.anchor_ns-(int64_t)i*1000000000LL)<10);}
 }
 assert(c.phase.reacquisitions==2);
 assert(llabs(c.phase.displacement_ns)<10);
}
static void oscillator_step(void) {
 static p4_clock_t c;p4_clock_init(&c,1200);uint64_t edge=1000000000;
 for(unsigned i=1;i<=1200;++i){edge+=i>=400?1000010000:1000000000;
  p4_clock_pps(&c,edge);assert(p4_clock_utc(&c,1795000000+i,edge+100000000));}
 assert(c.recovery.locked && llabs((int64_t)c.servo_period_ns-1000010000)<10);
 assert(llabs(c.phase.displacement_ns)<10);
}
static void kalman_forecasts(void) {
 const uint64_t origin=1000000000000000000ULL;
 const uint32_t period=999975000;
 p4_kalman_t k={0};
 for(unsigned i=0;i<=660;++i){
  uint64_t edge=origin+i*(uint64_t)period;
  p4_kalman_observe(&k,edge,edge+10,period+2,true);
 }
 assert(k.score[0].samples==600 && k.score[1].samples==20 && k.score[2].samples==10 && k.score[3].samples==2);
 assert(fabs(k.regression_rate_ppb+25000)<0.001 && k.regression_count==64);
 for(unsigned i=0;i<P4_KALMAN_HORIZONS;++i){
  assert(k.score[i].kalman_peak_ns<1);
  assert(k.score[i].pll_peak_ns==10+2*p4_kalman_horizon_s[i]);
  assert(k.score[i].regression_peak_ns<0.001);
  assert(k.score[i].regression_covered==k.score[i].samples);
 }
 uint64_t bad=origin+661*(uint64_t)period+5000;
 p4_kalman_observe(&k,bad,bad,period,true);
 assert(k.rejected==1 && k.resets==1 && !k.last_edge_ns);
 assert(k.score[0].samples==601 && fabs(k.score[0].kalman_peak_ns-5000)<1);
 assert(k.score[0].regression_covered==600 && k.score[0].regression_peak_ns==5000);
 p4_kalman_observe(&k,bad+period,bad+period,period,true);
 p4_kalman_observe(&k,bad+2*period,0,period,false);
 assert(k.resets==2 && k.warmup==0 && k.regression_count==0 && k.score[3].samples==2);
}
static void regression_rate_change(void) {
 p4_kalman_t k={0};uint64_t edge=1000000000;
 for(unsigned i=0;i<180;++i){
  uint32_t period=i<90?999975000:999975400;
  edge+=period;
  p4_kalman_observe(&k,edge,edge,period,true);
 }
 assert(k.regression_prunes>0 && k.regression_count==64);
 assert(fabs(k.regression_rate_ppb+24600)<0.001);
 assert(k.score[2].regression_peak_ns>0);
}
static void controlled_dropout(void) {
 const uint32_t period=999975000;
 uint64_t edge=1000000000000000000ULL;
 p4_kalman_t k={0};
 assert(!p4_dropout_start(&k,edge,30));
 for(unsigned i=0;i<90;++i){
  edge+=period;
  p4_kalman_observe(&k,edge,edge,period,true);
 }
 assert(!p4_dropout_start(&k,edge,31));
 assert(!p4_dropout_start(&k,edge+1600000000ULL,30));
 assert(p4_dropout_start(&k,edge,30));
 assert(!p4_dropout_start(&k,edge,60));
 for(unsigned age=1;age<=30;++age){
  edge+=period+10;
  p4_kalman_observe(&k,edge,edge,period+10,true);
  assert(k.dropout.score.samples==age);
  assert(fabs(k.dropout.latest.regression_ns-10*age)<0.001);
 }
 assert(k.dropout.state==P4_DROPOUT_COMPLETE && k.dropout.score.regression_covered==30);
 assert(k.dropout.score.regression_peak_ns==300 && k.last_edge_ns==edge);
 assert(!p4_dropout_cancel(&k));
 assert(p4_dropout_start(&k,edge,60));
 assert(p4_dropout_cancel(&k) && k.dropout.state==P4_DROPOUT_CANCELLED);
 assert(p4_dropout_start(&k,edge,300));
 edge+=period+5000;
 p4_kalman_observe(&k,edge,edge,period,true);
 assert(k.dropout.state==P4_DROPOUT_RUNNING && k.dropout.score.samples==1 && k.rejected==1);
 assert(k.dropout.score.regression_covered==0);
 edge+=2ULL*period;
 p4_kalman_observe(&k,edge,edge,period,true);
 assert(k.dropout.state==P4_DROPOUT_REFERENCE_LOST && k.dropout.score.samples==1);
}
int main(void){
 kalman_forecasts();
 regression_rate_change();
 controlled_dropout();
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
  assert(llabs((int64_t)c.period_ns-c.servo_period_ns)<=2000);
 }
 assert(c.phase.active && c.stability.count>900);
 p4_clock_sample(&c,c.raw_edge_ns+4000000000ULL);assert(!c.phase.active);
 p4_clock_fault(&c);assert(!c.phase.active);
 puts("P4 phase noise, outlier, reference step, gap, monotonicity and uncertainty tests passed");
}
