#!/usr/bin/env python3
"""Exercise the actual PTP history allocator and paging handler with fake heaps."""
from pathlib import Path
import subprocess
import tempfile

project = Path(__file__).resolve().parents[1]
source = (project / "main/p4_ptp.c").read_text()
constants = source[source.index("#define HISTORY_POINTS"):source.index("#define TS_FUTURE_NS")]
records = source[source.index("    uint32_t tick, phase_rms"):source.index("typedef struct {\n    p4_ptp_reference_t ref;")]
records = "typedef struct {\n" + records
allocator = source[source.index("static long_history_t *allocate_history("):source.index("static void record_history(")]
handler = source[source.index("static esp_err_t history_get("):source.index("static esp_err_t stats_reset(")]
prelude = r'''
#include <assert.h>
#include <stdbool.h>
#include <stdlib.h>
#include <stdint.h>
#include <inttypes.h>
#include <string.h>
#include <stdio.h>
#include <errno.h>
#define ESP_OK 0
#define ESP_FAIL -1
#define MALLOC_CAP_SPIRAM 1
#define MALLOC_CAP_INTERNAL 2
#define MALLOC_CAP_8BIT 4
#define portMAX_DELAY 0
typedef struct { const char *query; } httpd_req_t;
typedef int esp_err_t;
static bool has_psram=true, has_internal=true;
static char body[24000];
static void *heap_caps_calloc(size_t n,size_t size,unsigned caps) {
 assert(caps==(MALLOC_CAP_SPIRAM|MALLOC_CAP_8BIT) || caps==(MALLOC_CAP_INTERNAL|MALLOC_CAP_8BIT));
 return (caps & MALLOC_CAP_SPIRAM ? has_psram : has_internal) ? calloc(n,size) : NULL;
}
static int httpd_req_get_url_query_len(httpd_req_t *r) {return strlen(r->query);}
static int httpd_req_get_url_query_str(httpd_req_t *r,char *out,size_t size) {
 if (strlen(r->query)>=size) return ESP_FAIL;
 strcpy(out,r->query);return ESP_OK;
}
static int httpd_query_key_value(const char *q,const char *key,char *out,size_t size) {
 for (const char *p=q;*p;) {
  size_t k=strlen(key);
  if (!strncmp(p,key,k) && p[k]=='=') {
   size_t n=strcspn(p+k+1,"&");
   if(n>=size)return ESP_FAIL;
   memcpy(out,p+k+1,n);out[n]=0;return ESP_OK;
  }
  p+=strcspn(p,"&");
  if(*p)++p;
 }
 return ESP_FAIL;
}
static void xSemaphoreTake(int lock,int wait) {assert(lock==1 && wait==0);}
static void xSemaphoreGive(int lock) {assert(lock==1);}
static void httpd_resp_set_type(httpd_req_t *r,const char *type) {(void)r;assert(!strcmp(type,"application/json"));}
static int httpd_resp_sendstr_chunk(httpd_req_t *r,const char *data) {
 (void)r;if(data){assert(strlen(body)+strlen(data)<sizeof(body));strcat(body,data);}return ESP_OK;
}
static int bad(httpd_req_t *r,const char *status,const char *msg) {
 (void)r;assert(strstr(status,"400") && strstr(msg,"error"));return ESP_FAIL;
}
static const char *num(char out[24],int64_t n,bool valid) {
 if(!valid)return "null";
 snprintf(out,24,"%" PRId64,n);return out;
}
'''
state = r'''
static struct {
 int history_lock;
 long_history_t *history;
 history_t fast[FAST_POINTS];
 uint32_t fast_tick,history_tick,history_first,week_tick;
} ptp={.history_lock=1};
'''
cases = r'''
static void query(const char *q) {body[0]=0;assert(history_get(&(httpd_req_t){q})==ESP_OK);}
static bool contains_tick(unsigned second) {
 char key[64];snprintf(key,sizeof(key),"\"uptime_seconds\":%u,",second);return strstr(body,key)!=NULL;
}
int main(void) {
 ptp.history=allocate_history();
 assert(ptp.history && ptp.history->in_psram && ptp.history->minute_capacity==10080);
 ptp.history_first=1;ptp.history_tick=11000;
 for(unsigned t=921;t<=11000;t++)ptp.history->minute[t%WEEK_MINUTES].tick=t;
 query("minutes=10080");
 assert(contains_tick(11000*60) && !contains_tick(920*60));
 unsigned count=0;for(const char *p=body;*p;p++)count+=*p=='{';
 assert(count==60);
 query("minutes=60&before=60120");
 assert(contains_tick(1001*60) && contains_tick(1000*60) && !contains_tick(1002*60));
 query("minutes=60&before=55260");
 assert(!strcmp(body,"[]"));
 free(ptp.history);
 has_psram=false;
 ptp.history=allocate_history();
 assert(ptp.history && !ptp.history->in_psram && ptp.history->minute_capacity==1440);
 ptp.week_tick=2;ptp.history->hour[1].tick=1;ptp.history->hour[2].tick=2;
 query("minutes=10080");
 assert(contains_tick(3600) && contains_tick(7200));
 free(ptp.history);
 has_internal=false;ptp.history=allocate_history();assert(!ptp.history);
 ptp.fast_tick=40;ptp.fast[40].tick=40;query("minutes=1");assert(contains_tick(40));
 assert(history_get(&(httpd_req_t){"minutes=60&before=0"})==ESP_FAIL);
 puts("P4 PTP history: PSRAM week, bounded views, cursor, eviction, and fallback passed");
}
'''
with tempfile.TemporaryDirectory(prefix="p4-history-test-") as temp:
    file = Path(temp) / "test.c"
    file.write_text(prelude + constants + records + state + allocator + handler + cases)
    exe = Path(temp) / "test"
    for flags in ([], ["-fsanitize=address,undefined", "-fno-sanitize-recover=all"]):
        subprocess.run(["cc", "-std=c11", "-Wall", "-Wextra", "-Werror", *flags,
                        str(file), "-o", str(exe)], check=True)
        subprocess.run([str(exe)], check=True)
