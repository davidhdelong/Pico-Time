"""Test the actual startup supervisor's confirmation/rollback decisions."""
from pathlib import Path
import subprocess
import tempfile

root = Path(__file__).resolve().parents[2]
source = (root/'esp32_p4_ntp/main/p4_ota.c').read_text()
supervisor = source[source.index('static void update_supervisor('):source.index('void p4_ota_init(')]
prelude = r'''
#include <assert.h>
#include <setjmp.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include "p4_update.h"
#define pdTRUE 1
#define pdMS_TO_TICKS(n) (n)
#define ESP_OK 0
static const char *TAG="test";
static void log_stub(const char *tag,const char *format,...){(void)tag;(void)format;}
static const char *esp_err_to_name(int err){(void)err;return "error";}
#define ESP_LOGI(...) log_stub(__VA_ARGS__)
#define ESP_LOGE(...) log_stub(__VA_ARGS__)
typedef int esp_err_t;
static bool enabled,pending_verify;
static uint32_t live_tasks;
static unsigned ticks,mask;
static int valid_calls,rollback_calls,valid_error,notify,delay;
static jmp_buf done;
static int ulTaskNotifyTake(int clear,int timeout){
 assert(clear==1&&timeout==1000);++ticks;if(ticks==21)longjmp(done,1);
 if(ticks==11)live_tasks=mask;
 return notify;
}
static void vTaskDelay(int n){delay=n;}
static void esp_restart(void){longjmp(done,2);}
static int esp_ota_mark_app_valid_cancel_rollback(void){++valid_calls;return valid_error;}
static int esp_ota_mark_app_invalid_rollback_and_reboot(void){++rollback_calls;return -1;}
'''
cases = r'''
static void run(unsigned health,bool ready,bool pending,int failure,int reboot){
 mask=health;enabled=ready;pending_verify=pending;valid_error=failure;notify=reboot;
 ticks=valid_calls=rollback_calls=delay=0;live_tasks=P4_UPDATE_ALL_LIVE;
 int reason=setjmp(done);if(!reason)update_supervisor(NULL);
 if(reboot){assert(reason==2&&delay==1500);assert(!valid_calls&&!rollback_calls);return;}
 assert(reason==1);
 if(!pending){assert(!valid_calls&&!rollback_calls);return;}
 if(health==P4_UPDATE_ALL_LIVE&&ready&&!failure){assert(valid_calls==1&&!rollback_calls&&!pending_verify);}
 else{assert(rollback_calls==1&&!enabled&&pending_verify);}
}
int main(void){
 run(7,true,true,0,0);
 run(0,true,true,0,0);run(3,true,true,0,0);run(5,true,true,0,0);run(6,true,true,0,0);
 run(7,false,true,0,0);run(7,true,true,-1,0);run(0,true,false,0,0);run(7,true,false,0,1);
 puts("P4 actual startup supervisor: recent task liveness, failed key storage/confirmation, rollback and delayed reboot passed");
}
'''
with tempfile.TemporaryDirectory(prefix='p4-startup-test-') as folder:
    c = Path(folder)/'test.c'
    c.write_text(prelude+supervisor+cases)
    exe = str(Path(folder)/'test')
    subprocess.run(['cc', '-std=c11', '-Wall', '-Wextra', '-Werror',
                    '-I'+str(root/'esp32_p4_ntp/main'), str(c), '-o', exe], check=True)
    subprocess.run([exe], check=True)
