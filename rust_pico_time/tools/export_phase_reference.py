"""Extract original C message/PPS phase helpers for native tests only."""
from pathlib import Path
import sys
source=Path(sys.argv[1]).read_text()
def extract(start,end):
    first=source.index(start)
    return source[first:source.index(end,first)]
names=['RMC_PPS_MAX_OFFSET_US','RMC_PPS_MIN_OFFSET_US','RMC_PPS_MARGIN_US',
       'RMC_PPS_STD_MULT','RMC_PPS_EMA_SHIFT','RMC_PPS_BOOTSTRAP_SAMPLES',
       'RMC_PPS_BOOTSTRAP_MAX_OFFSET_US','ACCURACY_MODE','ACCURACY_RMC_MAX_WINDOW_US',
       'ACCURACY_RMC_RMS_MULT','ACCURACY_RMC_RMS_MARGIN_US']
defines='\n'.join(next(l for l in source.splitlines() if l.startswith(f'#define {n} ')) for n in names)
prefix='''
#include <stdint.h>
#include <stdbool.h>
#include <stdlib.h>
#include <math.h>
#include <string.h>
static bool rmc_epoch_valid,accuracy_mode;
static uint8_t rmc_phase_ok_count;
static int32_t rmc_pps_window_us,rmc_pps_avg_us;
static int64_t rmc_pps_var_us2;
static uint32_t rmc_pps_samples,pps_jitter_rms_us;
static uint64_t last_pps;
static uint64_t get_last_pps_time_ns(void) {return last_pps;}
'''
helpers=extract('static void reset_rmc_phase_tracking_locked(void) {','static void drift_estimator_reset')
helpers+=extract('static bool rmc_within_pps_window(uint64_t rmc_us) {','/* Caller holds stats_mutex')
end=source.index('} drift_estimator_t;')+len('} drift_estimator_t;')
prefix+=source[source.rfind('typedef struct {',0,end):end]+'\n'
helpers+=extract('static void drift_estimator_reset(drift_estimator_t *est) {', 'static void rtc_drift_reset(void) {')
wrapper='''
void phase_reference_reset(void) {reset_rmc_phase_tracking_locked();}
typedef struct {int32_t avg; int64_t variance; uint32_t samples; int32_t window; uint8_t consecutive;} phase_state;
bool phase_reference_step(uint64_t pps,uint64_t message,bool accuracy,uint32_t rms,phase_state *out) {
    last_pps=pps;accuracy_mode=accuracy;pps_jitter_rms_us=rms;
    rmc_pps_update_stats(message);
    bool accepted=rmc_within_pps_window(message/1000ULL);
    if (accepted) {if (rmc_phase_ok_count<255) rmc_phase_ok_count++;}
    else {rmc_phase_ok_count=0;}
    *out=(phase_state){rmc_pps_avg_us,rmc_pps_var_us2,rmc_pps_samples,rmc_pps_window_us,rmc_phase_ok_count};
    return accepted;
}
'''
wrapper+='''
static drift_estimator_t calendar_reference;
void calendar_reference_reset(void) { drift_estimator_reset(&calendar_reference); }
bool calendar_reference_step(int64_t epoch,double sample,double *slope) {
    drift_estimator_update(&calendar_reference,epoch,sample);
    return drift_estimator_slope_us_per_sec(&calendar_reference,slope,NULL);
}
'''
Path(sys.argv[2]).write_text(defines+'\n'+prefix+helpers+wrapper)
