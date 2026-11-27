"""Exercise the startup calibration loop actually compiled into main.c."""
from pathlib import Path
import subprocess
import tempfile
root=Path(__file__).resolve().parents[2]
s=(root/'esp32_p4_ntp/main/main.c').read_text()
calibration=s[s.index('    p4_capture_alignment_t alignment='):s.index('    p4_clock_init(&clock_state, origin_bound_ns);')]
prelude=r'''
#include "p4_capture.h"
#include <assert.h>
#include <stdio.h>
#define P4_TICK_NS 100u
#define ESP_ERROR_CHECK(x) assert((x)==0)
static const int edge_timer=1,read_timer=2;
static uint64_t read_origin_ns,origin_bound_ns;
static unsigned calls;
static int gptimer_get_raw_count(int timer,uint64_t *ticks) {
    unsigned trial=calls/3,part=calls++%3;
    assert(timer==(part==1?read_timer:edge_timer));
    uint64_t before=1000+100*trial;
    *ticks=part==0?before:part==1?before-99:before+(trial==17?2:20);
    return 0;
}
static void calibrate(void) {
'''
end=r'''
}
int main(void) {
 calibrate();assert(calls==64*3 && read_origin_ns==10000 && origin_bound_ns==300);
 puts("P4 actual startup calibration: 64 bounded read triplets, narrowest origin and tick allowance passed");
}
'''
with tempfile.TemporaryDirectory(prefix='p4-capture-') as folder:
    unit=Path(folder)/'capture.c';unit.write_text(prelude+calibration+end)
    for flags in [[],['-fsanitize=address,undefined','-fno-sanitize-recover=all']]:
        exe=Path(folder)/'capture'
        subprocess.run(['cc','-std=c11','-Wall','-Wextra','-Werror',*flags,'-I'+str(root/'esp32_p4_ntp/main'),str(unit),'-o',str(exe)],check=True)
        subprocess.run([str(exe)],check=True)
