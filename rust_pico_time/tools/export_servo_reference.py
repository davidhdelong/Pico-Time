"""Extract the deployed C servo for host-only differential regression tests."""
from pathlib import Path
import sys

source = Path(sys.argv[1]).read_text()
start = source.index('static uint64_t median_u64(const uint64_t *values, uint32_t count) {')
end = source.index('static void rtc_sqw_irq_handler', start)
names = ['PPS_AB_ALPHA_SHIFT', 'PPS_AB_BETA_SHIFT', 'PPS_MEDIAN_WINDOW',
         'PPS_OUTLIER_FLOOR_NS', 'PPS_PLL_MIN_US', 'PPS_PLL_MAX_US']
definitions = []
for name in names:
    definitions.append(next(line for line in source.splitlines()
                            if line.startswith(f'#define {name} ')))
preamble = '''
#include <stdint.h>
#include <stdbool.h>
#include <string.h>
'''
globals_and_wrapper = '''
static uint64_t ab_period_ns;
static int64_t ab_period_rate_ns_per_sec;
static bool ab_servo_valid;
static uint64_t ab_interval_history[PPS_MEDIAN_WINDOW];
static uint32_t ab_interval_history_count, ab_interval_history_index;
static uint32_t pps_outliers_rejected, pll_interval_ns;
'''
wrapper = '''
void servo_reference_reset(bool valid, uint64_t period, int64_t rate) {
    ab_servo_valid=valid; ab_period_ns=period; ab_period_rate_ns_per_sec=rate;
    ab_interval_history_count=ab_interval_history_index=pps_outliers_rejected=0;
    memset(ab_interval_history,0,sizeof(ab_interval_history));
}
typedef struct {
    uint64_t period; int64_t rate, innovation;
    uint64_t median, mad, threshold; uint32_t rejected; bool valid;
} servo_reference_state;
bool servo_reference_update(uint64_t measured, servo_reference_state *out) {
    int64_t innovation=0;
    bool accepted=ab_servo_update(measured,&innovation);
    *out=(servo_reference_state){ab_period_ns, ab_period_rate_ns_per_sec,
        innovation, median_u64(ab_interval_history,ab_interval_history_count),
        ab_mad_ns(),ab_outlier_threshold_ns(),pps_outliers_rejected,ab_servo_valid};
    return accepted;
}
'''
Path(sys.argv[2]).write_text(preamble + '\n'.join(definitions) + '\n' +
                           globals_and_wrapper + source[start:end] + wrapper)
