#include "p4_clock.h"
#include <assert.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct {int64_t period,rate;bool valid;} baseline_t;
static int64_t forecast(const baseline_t *s){return s->period+s->rate;}
static uint32_t update(baseline_t *s,uint32_t measured) {
    if(!s->valid){s->valid=true;s->period=measured;return measured;}
    int64_t predicted=forecast(s),innovation=(int64_t)measured-predicted;
    s->rate+=innovation/64;
    if(s->rate>200000)s->rate=200000;
    if(s->rate< -200000)s->rate= -200000;
    s->period=predicted+innovation/8;
    if(s->period<995000000)s->period=995000000;
    if(s->period>1005000000)s->period=1005000000;
    return (uint32_t)s->period;
}
static uint32_t random_state=1234567;
static int noise(void){random_state=random_state*1664525u+1013904223u;return (int)(random_state%2001)-1000;}
static void learning_and_shift(bool correlated_jitter) {
    p4_learning_t l={0};baseline_t b={.period=1000000000};
    unsigned active=0;double baseline_error=0,learned_error=0,true_edge=0;
    uint64_t previous_capture=0;
    for(unsigned n=1;n<=2400;++n) {
        double true_period=1000025000.0+0.2*n;
        true_edge+=true_period;
        double jitter=noise();
        if(correlated_jitter)jitter+=3000*sin(0.27*n);
        uint64_t captured=(uint64_t)llround((true_edge+jitter)/100.0)*100;
        uint32_t measured=(uint32_t)(captured-previous_capture);previous_capture=captured;
        int64_t predicted=forecast(&b);uint32_t baseline=update(&b,measured);
        double previous_correction=l.correction_ns;
        uint32_t served=p4_learning_observe(&l,measured,predicted,baseline);
        assert(llabs((int64_t)served-baseline)<=2000);
        if(l.active)assert(fabs(l.correction_ns-previous_correction)<=25.001);
        if(n<192)assert(!l.active);
        if(n>600) {
            active+=l.active;
            baseline_error+=pow(baseline-true_period,2);
            learned_error+=pow(served-true_period,2);
        }
    }
    p4_learning_status_t s=p4_learning_status(&l);
    printf("Synthetic drift/jitter: active %u/1800; period RMSE baseline %.3f ns, learner %.3f ns; forecast RMSE %.3f vs %.3f ns\n",
        active,sqrt(baseline_error/1800),sqrt(learned_error/1800),s.ml_rmse_ns,s.ab_rmse_ns);
    /* Require a substantial advantage before applying the predictor. */
    if(correlated_jitter)assert(active>100 && learned_error<baseline_error);
    else assert(active==0 && learned_error==baseline_error);
    bool fell_back=false;
    for(unsigned n=2401;n<=2420;++n) {
        uint32_t measured=1000025000+4000+(uint32_t)llround(0.2*n);
        int64_t predicted=forecast(&b);uint32_t baseline=update(&b,measured);
        uint32_t served=p4_learning_observe(&l,measured,predicted,baseline);
        assert(llabs((int64_t)served-baseline)<=2000);
        if(n<=2408 && !l.active)fell_back=true;
    }
    assert(fell_back);
    p4_learning_reset(&l);assert(l.samples==0 && !l.active && !l.fitted && l.correction_ns==0);
    /* Perfect baseline has nothing to improve: learning cannot invent a gain. */
    for(unsigned n=0;n<1000;++n)
        assert(p4_learning_observe(&l,1000000000,1000000000,1000000000)==1000000000);
    assert(l.fitted && !l.active && !strcmp(p4_learning_mode(&(p4_learning_status_t){.fitted=true,.validation_samples=64}),"BASELINE"));
    assert(p4_learning_observe(&l,0,1000000000,1000000000)==1000000000 && l.samples==0);
    for(unsigned n=0;n<600;++n)(void)p4_learning_observe(&l,995000000+n*1000,995000000+n*1000,995000000+n*1000);
    assert(!l.fitted && !l.active); /* Excessively fast trend cannot qualify. */
    l.prediction_valid=true;l.prediction_ns=NAN;
    assert(p4_learning_observe(&l,1000000000,1000000000,1000000000)==1000000000);
    assert(!l.fitted && l.samples==0);
}
static void seed_scores(p4_learning_t *l, unsigned error) {
    /* Hold the rolling score steady to isolate the transition rule. */
    l->validation_count=P4_LEARN_VALIDATION;
    l->sum_ab=10000.0*P4_LEARN_VALIDATION;
    l->sum_ml=error*error*P4_LEARN_VALIDATION;
    for(unsigned i=0;i<P4_LEARN_VALIDATION;++i) {
        l->errors_ab[i]=10000;
        l->errors_ml[i]=error*error;
    }
}
static uint32_t observe_score(p4_learning_t *l, unsigned error) {
    l->prediction_ns=1000000000+error;
    return p4_learning_observe(l,1000000000,1000000100,999999600);
}
static void learning_hysteresis(void) {
    p4_learning_t l={0};
    for(unsigned i=0;i<300;++i)(void)p4_learning_observe(&l,1000000000,1000000000,1000000000);
    assert(l.prediction_valid && !l.active);
    seed_scores(&l,90); /* MSE ratio 0.81, strong evidence to enter. */
    for(unsigned i=0;i<29;++i)assert(observe_score(&l,90)==999999600 && !l.active);
    seed_scores(&l,95); /* MSE ratio 0.9025, inside the deadband. */
    assert(observe_score(&l,95)==999999600 && !l.active);
    seed_scores(&l,90);
    for(unsigned i=0;i<29;++i)assert(observe_score(&l,90)==999999600 && !l.active);
    assert(observe_score(&l,90)==999999625 && l.active);
    seed_scores(&l,95);
    for(unsigned i=0;i<60;++i){(void)observe_score(&l,95);assert(l.active);}
    assert(l.correction_ns==100);
    seed_scores(&l,100); /* Tied errors: 30 updates to release the learner. */
    for(unsigned i=0;i<29;++i)assert(observe_score(&l,100)==999999700 && l.active);
    assert(observe_score(&l,100)==999999675 && !l.active);
    assert(observe_score(&l,100)==999999650);
    /* A large forecast miss bypasses the slew even during a normal release. */
    assert(observe_score(&l,2201)==999999600);
    assert(!l.active && l.correction_ns==0 && l.transition_streak==0 && l.guard_rejections==1);
}
static int64_t utc_ns(p4_sample_t s){return s.time.unix_sec*1000000000LL+(int64_t)(((uint64_t)s.time.fraction*1000000000ULL)>>32);}
static void integration(void) {
    random_state=1234567;
    p4_clock_t c;p4_clock_init(&c,2000);uint64_t edge=1000000000;double true_edge=1e9;
    int64_t previous_utc=0;unsigned active=0;
    for(unsigned n=1;n<=1600;++n) {
        true_edge+=1000025000+0.2*n;
        edge=(uint64_t)llround((true_edge+noise()+2000*sin(0.30*n))/100.0)*100;
        if(n>10) {
            p4_sample_t before=p4_clock_sample(&c,edge-1000000);
            assert(before.locked && utc_ns(before)>=previous_utc);previous_utc=utc_ns(before);
        }
        assert(p4_clock_pps(&c,edge)==(n!=1));
        if(n>10) {
            p4_sample_t after=p4_clock_sample(&c,edge+1000000);
            assert(after.locked && utc_ns(after)>=previous_utc);previous_utc=utc_ns(after);
        }
        assert(p4_clock_utc(&c,1795000000+n,edge+100000000));
        p4_sample_t s=p4_clock_sample(&c,edge+500000000);
        if(s.locked) {
            assert(utc_ns(s)>=previous_utc);previous_utc=utc_ns(s);
            active+=c.learning.active;
            assert(s.uncertainty.total_ns>=102000);
            assert(llabs((int64_t)c.period_ns-c.servo_period_ns)<=2000);
        }
    }
    assert(active>0 && c.learning.samples>1000);
    p4_clock_t expired=c;
    assert(!p4_clock_sample(&expired,edge+4000000000ULL).locked);
    assert(expired.learning.samples==0 && expired.period_ns==expired.servo_period_ns);
    p4_clock_t fault=c;p4_clock_fault(&fault);
    assert(fault.learning.samples==0 && !fault.learning.active && fault.period_ns==fault.servo_period_ns);
    p4_clock_t gap=c;p4_clock_pps(&gap,edge+3000000000ULL);
    assert(gap.learning.samples==0 && !gap.recovery.locked);
    p4_clock_t baseline=c;baseline.period_ns=baseline.servo_period_ns;
    p4_sample_t learned_sample=p4_clock_sample(&c,edge+600000000);
    p4_sample_t baseline_sample=p4_clock_sample(&baseline,edge+600000000);
    assert(learned_sample.uncertainty.growth_ns>=baseline_sample.uncertainty.growth_ns);
    assert(learned_sample.uncertainty.frequency_uncertainty_ppm>=baseline_sample.uncertainty.frequency_uncertainty_ppm);
    /* Missing UTC cannot be replaced by a learned frequency model. */
    for(unsigned i=0;i<4;++i){edge+=1000025000;p4_clock_pps(&c,edge);}
    assert(!p4_clock_sample(&c,edge+100000000).locked && c.learning.samples==0);
    for(unsigned i=0;i<210;++i) {
        edge+=1000025000;p4_clock_pps(&c,edge);
        assert(p4_clock_utc(&c,1795001605+i,edge+100000000));
    }
    assert(c.learning.samples>0);
    assert(p4_clock_utc(&c,c.epoch_s+86400,edge+100000000));
    assert(!c.recovery.locked && c.learning.samples==0 && !p4_clock_sample(&c,edge+200000000).locked);
    p4_clock_fault(&c);assert(c.learning.samples==0 && c.period_ns==c.servo_period_ns);
    uint8_t q[48]={0x23},r[48];assert(p4_ntp_reply(&c,q,48,edge+300000000,edge+301000000,r));
    assert(r[1]==16 && r[0]>>6==3);
    /* A lost/invalid PPS interval resets training and still needs recovery. */
    edge+=3000000000ULL;p4_clock_pps(&c,edge);
    assert(c.learning.samples==0 && !c.recovery.locked);
}
int main(void) {
    for(unsigned seed=1;seed<=3;++seed) {
        random_state=seed*1234567;learning_and_shift(false);
        random_state=seed*1234567;learning_and_shift(true);
    }
    learning_hysteresis();
    integration();
    puts("P4 learner: causal validation, synthetic stability improvement, step fallback, correction bounds, monotonic UTC, source loss and fault recovery passed");
}
