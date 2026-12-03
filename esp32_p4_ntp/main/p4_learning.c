#include "p4_learning.h"
#include <math.h>
#include <string.h>

#define LEARNING_ENTRY_MSE_RATIO 0.85
#define LEARNING_EXIT_MSE_RATIO 0.95
#define LEARNING_TRANSITION_SAMPLES 30u
#define LEARNING_SLEW_NS 25.0

void p4_learning_reset(p4_learning_t *l) { memset(l,0,sizeof(*l)); }
static bool plausible(double period) {
    return isfinite(period) && period>=995000000.0 && period<=1005000000.0;
}
static void clear_validation(p4_learning_t *l) {
    l->validation_count=l->validation_next=0;l->sum_ml=l->sum_ab=0;
    l->active=false;l->correction_ns=0;l->transition_streak=0;
}
static void fit(p4_learning_t *l) {
    /* Recenter time on the most recent block center and frequency on 1e9.
     * No large absolute timestamps enter the normal equations. */
    if(l->count<P4_LEARN_MIN_BLOCKS)return;
    double sx=0,sy=0,sxx=0,sxy=0;
    for(unsigned i=0;i<l->count;++i) {
        double x=((double)i-(l->count-1))*P4_LEARN_BLOCK;
        double y=l->blocks[(l->next+P4_LEARN_WINDOW-l->count+i)%P4_LEARN_WINDOW];
        sx+=x;sy+=y;sxx+=x*x;sxy+=x*y;
    }
    double denominator=l->count*sxx-sx*sx;
    double slope=(l->count*sxy-sx*sy)/denominator;
    double intercept=(sy-slope*sx)/l->count;
    /* This predictor is for slow drift, not receiver jumps or clock faults. */
    l->fitted=isfinite(slope) && isfinite(intercept) && fabs(slope)<=100.0 &&
        plausible(1e9+intercept);
    if(l->fitted) {
        l->intercept_ns=intercept;l->slope_ns_s=slope;l->fit_sample=l->samples;
    } else clear_validation(l);
}
uint32_t p4_learning_observe(p4_learning_t *l,uint32_t measured,int64_t ab_prediction,uint32_t ab_period) {
    if(!plausible(measured) || !plausible((double)ab_prediction) || !plausible(ab_period)) {
        p4_learning_reset(l);return ab_period;
    }
    /* Score the stored forecast against a sample it has never seen, before
     * incorporating that sample into the regression. Compare with the actual
     * alpha-beta one-step forecast from the same preceding PPS. */
    if(l->prediction_valid) {
        double em=(double)measured-l->prediction_ns,eb=(double)measured-ab_prediction;
        if(!isfinite(em) || !isfinite(eb)) {
            p4_learning_reset(l);return ab_period;
        }
        if(fabs(em)>fabs(eb)+2000.0) {
            ++l->guard_rejections;clear_validation(l);
        } else {
            unsigned index=l->validation_next;
            if(l->validation_count==P4_LEARN_VALIDATION) {
                l->sum_ml-=l->errors_ml[index];l->sum_ab-=l->errors_ab[index];
            } else ++l->validation_count;
            l->errors_ml[index]=em*em;l->errors_ab[index]=eb*eb;
            l->sum_ml+=em*em;l->sum_ab+=eb*eb;
            l->validation_next=(index+1)%P4_LEARN_VALIDATION;
        }
    }
    ++l->samples;l->block_sum+=measured;
    if(++l->block_samples==P4_LEARN_BLOCK) {
        l->blocks[l->next]=(double)l->block_sum/P4_LEARN_BLOCK-1e9;
        l->next=(l->next+1)%P4_LEARN_WINDOW;
        if(l->count<P4_LEARN_WINDOW)++l->count;
        if(l->blocks_total<UINT32_MAX)++l->blocks_total;
        l->block_sum=0;l->block_samples=0;fit(l);
    }
    l->prediction_valid=l->fitted;
    if(l->fitted) {
        double age=(double)(l->samples-l->fit_sample)+(P4_LEARN_BLOCK+1)/2.0;
        l->prediction_ns=1e9+l->intercept_ns+l->slope_ns_s*age;
        l->prediction_valid=plausible(l->prediction_ns);
    }
    if(!l->prediction_valid)clear_validation(l);
    double delta=l->prediction_ns-ab_period;
    bool valid=l->prediction_valid && l->validation_count==P4_LEARN_VALIDATION &&
        isfinite(l->sum_ab) && isfinite(l->sum_ml) && l->sum_ab>=0 && l->sum_ml>=0 &&
        isfinite(delta) && fabs(delta)<=4*P4_LEARN_MAX_CORRECTION_NS;
    if(!valid) {
        l->active=false;l->correction_ns=0;l->transition_streak=0;
        return ab_period;
    }
    bool change=l->active ? l->sum_ml>=LEARNING_EXIT_MSE_RATIO*l->sum_ab :
        l->sum_ml<LEARNING_ENTRY_MSE_RATIO*l->sum_ab;
    if(!change)l->transition_streak=0;
    else if(++l->transition_streak>=LEARNING_TRANSITION_SAMPLES) {
        l->active=!l->active;
        l->transition_streak=0;
    }
    /* Score-driven transitions slew. Invalid inputs and guard failures clear
     * the correction immediately. The delta gate bounds the active target. */
    double target=l->active?delta*0.25:0.0;
    double step=target-l->correction_ns;
    l->correction_ns+=fmax(-LEARNING_SLEW_NS,fmin(LEARNING_SLEW_NS,step));
    int64_t result=(int64_t)ab_period+llround(l->correction_ns);
    if(result<995000000 || result>1005000000) {
        l->active=false;l->correction_ns=0;l->transition_streak=0;return ab_period;
    }
    return (uint32_t)result;
}
p4_learning_status_t p4_learning_status(const p4_learning_t *l) {
    return (p4_learning_status_t){
        .ml_rmse_ns=l->validation_count ? sqrt(fmax(0,l->sum_ml)/l->validation_count) : 0,
        .ab_rmse_ns=l->validation_count ? sqrt(fmax(0,l->sum_ab)/l->validation_count) : 0,
        .correction_ns=l->correction_ns,.prediction_ns=l->prediction_valid ? l->prediction_ns : 0,
        .drift_ns_s=l->fitted ? l->slope_ns_s : 0,.blocks=l->blocks_total,
        .validation_samples=l->validation_count,.guard_rejections=l->guard_rejections,
        .fitted=l->fitted && l->prediction_valid,.active=l->active};
}
const char *p4_learning_mode(const p4_learning_status_t *s) {
    if(s->active)return "ACTIVE";
    if(!s->fitted)return "TRAINING";
    return s->validation_samples<P4_LEARN_VALIDATION ? "VALIDATING" : "BASELINE";
}
