/* Score the previous production prediction before each captured interval is
 * observed. Input: sequence,interval_ns (CSV without a header). */
#include "p4_clock.h"
#include <inttypes.h>
#include <math.h>
#include <stdio.h>

int main(int argc, char **argv) {
    if (argc != 1) {
        fprintf(stderr,"Usage: %s < sequence-interval.csv\n",argv[0]);
        return 2;
    }
    static p4_clock_t clock;
    uint64_t sequence,previous=0,edge=0;
    int64_t epoch=1795000000;
    uint32_t interval;
    unsigned count=0,gaps=0;
    double fit_square=0,served_square=0,peak=0;
    while (scanf("%" SCNu64 ",%" SCNu32,&sequence,&interval)==2) {
        bool valid=interval>=995000000 && interval<=1005000000;
        if (!previous || sequence!=previous+1 || !valid) {
            p4_clock_init(&clock,1000);
            edge=1000000000;
            p4_clock_pps(&clock,edge);
            p4_clock_utc(&clock,epoch,edge+100000000);
            if (previous) ++gaps;
        }
        previous=sequence;
        if (!valid) continue;
        if (clock.regression.ready) {
            double fit=(double)interval-clock.frequency_period_ns;
            double served=(double)interval-clock.period_ns;
            fit_square+=fit*fit;
            served_square+=served*served;
            peak=fmax(peak,fabs(served));
            ++count;
        }
        edge+=interval;
        p4_clock_pps(&clock,edge);
        p4_clock_utc(&clock,++epoch,edge+100000000);
    }
    if (!count) {
        fputs("Need a continuous, qualified PPS fit before scoring\n",stderr);
        return 1;
    }
    p4_stability_status_t stats=p4_stability_status(&clock.stability);
    printf("{\"samples\":%u,\"gaps\":%u,\"regression_rmse_ns\":%.6f,\"served_period_rmse_ns\":%.6f,"
           "\"served_period_peak_ns\":%.6f,\"stability_window_s\":%u,"
           "\"stability_terms\":[%u,%u,%u,%u],\"stability_adev_ppb\":[",
        count,gaps,sqrt(fit_square/count),sqrt(served_square/count),peak,
        stats.window_s,stats.terms[0],stats.terms[1],stats.terms[2],stats.terms[3]);
    for (unsigned i=0;i<4;++i) {
        if (i) putchar(',');
        if (stats.valid_mask&(1u<<i)) printf("%.9f",stats.adev_ppb[i]);
        else printf("null");
    }
    puts("]}");
    return 0;
}
