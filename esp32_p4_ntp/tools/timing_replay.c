/* Replay captured PPS intervals through the actual current servo and the old
 * integer implementation. Input: sequence,interval_ns (CSV, no header).
 * Forecast is scored BEFORE observing the next interval. This measures
 * prediction consistency, not absolute UTC accuracy or network performance. */
#include "p4_clock.h"
#include <inttypes.h>
#include <math.h>
#include <stdio.h>
#include <string.h>

int main(int argc,char **argv) {
    bool with_learning=argc==2&&!strcmp(argv[1],"--with-learning");
    if(argc>2 || (argc==2&&!with_learning)){fputs("Usage: timing_replay [--with-learning] < sequence-interval.csv\n",stderr);return 2;}
    p4_learning_t learner={0};double previous_learned=1e9;
    uint64_t sequence,previous=0,edge=1000000000ULL;uint32_t interval;
    static p4_stability_t stability;static p4_adaptive_t adaptive;
    unsigned slow=0,fast=0,switches=0;double served=1e9,base_square=0,selected_square=0;
    p4_clock_t clock;p4_clock_init(&clock,1000);
    int64_t old_period=1000000000,old_rate=0;unsigned warm=0,count=0,gaps=0;
    double old_square=0,new_square=0;
    while(scanf("%" SCNu64 ",%" SCNu32,&sequence,&interval)==2) {
        if(!previous || sequence!=previous+1 || interval<995000000 || interval>1005000000) {
            p4_clock_init(&clock,1000);edge=1000000000ULL;
            memset(&stability,0,sizeof(stability));p4_adaptive_reset(&adaptive);
            p4_stability_observe(&stability,edge);served=1e9;p4_learning_reset(&learner);previous_learned=1e9;
            (void)p4_clock_pps(&clock,edge);warm=0;old_period=interval;old_rate=0;
            if(previous)++gaps;
        }
        previous=sequence;
        if(interval<995000000 || interval>1005000000)continue;
        int64_t old_prediction=old_period+old_rate;
        if(++warm>120) {
            double a=(double)interval-old_prediction;
            double b=(double)interval-((int64_t)clock.servo_period_ns+clock.period_rate);
            old_square+=a*a;new_square+=b*b;++count;
            base_square+=pow((double)interval-previous_learned,2);
            selected_square+=pow((double)interval-served,2);
        }
        int64_t innovation=(int64_t)interval-old_prediction;
        old_rate+=innovation/64;
        if(old_rate>200000)old_rate=200000;
        if(old_rate< -200000)old_rate= -200000;
        old_period=old_prediction+innovation/8;
        if(old_period<995000000)old_period=995000000;
        if(old_period>1005000000)old_period=1005000000;
        int64_t ab_prediction=(int64_t)clock.servo_period_ns+clock.period_rate;
        edge+=interval;(void)p4_clock_pps(&clock,edge);p4_stability_observe(&stability,edge);
        p4_stability_status_t stats=p4_stability_status(&stability);
        uint32_t learned=with_learning?p4_learning_observe(&learner,interval,ab_prediction,clock.servo_period_ns):clock.servo_period_ns;
        unsigned previous_switches=adaptive.switches;
        served=p4_adaptive_observe(&adaptive,interval,clock.servo_period_ns,learned,with_learning&&learner.active,&stats);
        switches+=adaptive.switches-previous_switches;
        previous_learned=learned;
        slow+=adaptive.source==P4_ADAPT_SLOW;fast+=adaptive.source==P4_ADAPT_FAST;
    }
    if(!count){fputs("Need at least 121 consecutive valid intervals\n",stderr);return 1;}
    p4_stability_status_t stats=p4_stability_status(&stability);
    printf("{\"learning_enabled\":%s,\"samples\":%u,\"gaps\":%u,\"legacy_forecast_rmse_ns\":%.6f,\"fractional_forecast_rmse_ns\":%.6f,"
           "\"baseline_interpolation_rmse_ns\":%.6f,\"adaptive_interpolation_rmse_ns\":%.6f,\"slow_samples\":%u,\"fast_samples\":%u,\"frequency_switches\":%u,"
           "\"stability_window_s\":%u,\"stability_terms\":[%u,%u,%u,%u],\"stability_adev_ppb\":[",
        with_learning?"true":"false",count,gaps,sqrt(old_square/count),sqrt(new_square/count),sqrt(base_square/count),sqrt(selected_square/count),slow,fast,switches,
        stats.window_s,stats.terms[0],stats.terms[1],stats.terms[2],stats.terms[3]);
    for(unsigned i=0;i<4;++i){if(i)putchar(',');if(stats.valid_mask&(1u<<i))printf("%.9f",stats.adev_ppb[i]);else printf("null");}
    puts("]}");return 0;
}
