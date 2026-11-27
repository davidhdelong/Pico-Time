"""Compile the actual PCNT IRQ callback with hardware/queue fault injection."""
from pathlib import Path
import subprocess
import tempfile
source=Path('esp32_p4_ntp/main/main.c').read_text()
callback=source[source.index('static bool IRAM_ATTR on_signal('):source.index('static void rtc_capture_task(')]
prelude=r'''
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include "board.h"
#include "p4_rtc.h"
#define IRAM_ATTR
#define ESP_OK 0
#define pdFALSE 0
#define pdTRUE 1
typedef int BaseType_t;
typedef void *pcnt_unit_handle_t;
typedef struct {int watch_point_value;} pcnt_watch_event_data_t;
typedef struct {uint64_t ns,bound_ns;uint32_t sequence;} signal_event_t;
static uint32_t signal_sequence,signal_reports,signal_drops;
static uint32_t signal_read_errors,signal_bound_errors,signal_queue_errors,signal_lag_max,signal_compensated;
static bool signal_half;
static int signal_queue,count,read_error,queue_error;
static uint64_t ticks[2];static unsigned reads;
static signal_event_t saved;
static uint64_t now_ns(void){assert(reads<2);return ticks[reads++];}
static int pcnt_unit_get_count(pcnt_unit_handle_t u,int *v){(void)u;*v=count;return read_error;}
static int xQueueSendFromISR(int q,const signal_event_t *v,BaseType_t *wake) {
 (void)q;if(queue_error)return pdFALSE;saved=*v;*wake=pdTRUE;return pdTRUE;
}
'''
main=r'''
static bool fire(int counter,uint64_t before,uint64_t after) {
 count=counter;ticks[0]=before;ticks[1]=after;reads=0;
 pcnt_watch_event_data_t event={.watch_point_value=16384};return on_signal(NULL,&event,NULL);
}
static void reset(void) {
 signal_half=false;signal_sequence=signal_reports=signal_drops=0;queue_error=read_error=0;
 signal_read_errors=signal_bound_errors=signal_queue_errors=signal_lag_max=signal_compensated=0;
}
static bool report(int counter,uint64_t before,uint64_t after) {
 assert(!fire(999,0,0) && reads==0); /* unused half never reads the timer/count */
 return fire(counter,before,after);
}
int main(void) {
 reset();assert(report(1,2000000,2000100));
 assert(saved.ns==1954050 && saved.sequence==1 && saved.bound_ns==16150);
 assert(signal_reports==1 && signal_drops==0);
 assert(report(3,3000000,3000100));assert(signal_drops==0 && signal_compensated==1);
 assert(report(128,5000000,5000100));
 assert(saved.bound_ns<100000 && saved.ns<1200000 && signal_lag_max==128 && signal_compensated==2);
 reset();read_error=1;assert(!report(0,1000000,1000100) && signal_drops==1 && signal_read_errors==1);
 reset();assert(!report(-1,1000000,1000100) && signal_bound_errors==1);
 reset();assert(!report(0,2000000,1000000) && signal_bound_errors==1);
 reset();assert(!report(200,10000000,10000100) && signal_bound_errors==1);
 reset();assert(!report(0,1000000,1300000) && signal_bound_errors==1);
 reset();queue_error=1;assert(!report(0,2000000,2000100));
 assert(signal_drops==1 && signal_reports==1 && signal_sequence==1 && signal_queue_errors==1);
 reset();signal_sequence=UINT32_MAX;assert(report(0,2000000,2000100));assert(saved.sequence==0);
 /* Ground-truth reset at 1 second. Vary true cycle length, unknown cycle
  * phase, IRQ delay and the count read bracket; every accepted bound must
  * contain that reset, including delays that used to discard calibration. */
 for(int n=0;n<200;++n)for(unsigned cycle=30000;cycle<=31000;cycle+=100) {
  for(unsigned phase=0;phase<cycle;phase+=3000) {
   uint64_t truth=1000000000ULL,read=truth+(uint64_t)n*cycle+phase;
   uint64_t edge,bound;
   bool ok=p4_rtc_capture_time(n,read-50,read+150,&edge,&bound);
   if(n<=128)assert(ok);
   if(ok){assert(bound<=100000);assert(edge>truth?edge-truth<=bound:truth-edge<=bound);}
  }
 }
 uint64_t edge,bound;
 assert(!p4_rtc_capture_time(16384,1000000000,1000000100,&edge,&bound));
 assert(!p4_rtc_capture_time(0,1000000000,UINT64_MAX,&edge,&bound));
 puts("P4 actual PCNT callback: delayed IRQ correction, truth inside unchanged 100us bound, unused half ignored, read/bound/queue faults and wrap passed");
}
'''
with tempfile.TemporaryDirectory(prefix='p4-counter-') as folder:
    folder=Path(folder);unit=folder/'counter.c';unit.write_text(prelude+callback+main)
    for mode,flags in [('normal',[]),('sanitized',['-fsanitize=address,undefined,float-cast-overflow','-fno-sanitize-recover=all'])]:
        exe=folder/mode
        subprocess.run(['cc','-std=c11','-Wall','-Wextra','-Werror','-I.','-Iesp32_p4_ntp/main',*flags,str(unit),'-o',str(exe)],check=True)
        subprocess.run([str(exe)],check=True)
