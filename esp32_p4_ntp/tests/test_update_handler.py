"""Exercise the actual upload handler with fragmented TCP and flash failures.

IDF flash calls are fault-injected stubs; this does not claim hardware rollback
or power interruption validation. SDK image checksum validation runs on-device.
"""
from pathlib import Path
import subprocess
import tempfile

root = Path(__file__).resolve().parents[2]
source = (root / 'esp32_p4_ntp/main/p4_ota.c').read_text()
auth = source[source.index('bool p4_ota_authenticated('):source.index('static esp_err_t update_post(')]
reject = source[source.index('static esp_err_t reject('):source.index('static esp_err_t update_info(')]
handler = source[source.index('static esp_err_t update_post('):source.index('esp_err_t p4_ota_register(')]
prelude = r'''
#include <assert.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "p4_update.h"
#define P4_GNSS_UBX 1
#define ESP_OK 0
#define ESP_FAIL -1
#define OTA_WITH_SEQUENTIAL_WRITES 0xfffffffeu
typedef int esp_err_t;
typedef unsigned esp_ota_handle_t;
typedef struct {unsigned address;size_t size;} esp_partition_t;
typedef struct {unsigned revision;} esp_chip_info_t;
typedef struct {size_t content_len,offset,fragment,available;const uint8_t *data;const char *key,*type;} httpd_req_t;
static char upload_key[65];
static _Atomic bool enabled=true,busy=false,pending_verify=false;
static int supervisor=1,update_mutex=1,mutex_free=1;
static esp_partition_t running={0x20000,P4_UPDATE_SLOT_SIZE},next={0x200000,P4_UPDATE_SLOT_SIZE};
static int begun,writes,ended,aborted,selected,notified,fail_begin,fail_write,fail_end,fail_select,expired,fail_send;
static size_t stored;static uint8_t flash[8192];static char status[64],response[256];
static const esp_partition_t *esp_ota_get_running_partition(void){return &running;}
static const esp_partition_t *esp_ota_get_next_update_partition(void *p){(void)p;return &next;}
static void esp_chip_info(esp_chip_info_t *p){p->revision=302;}
static int64_t esp_timer_get_time(void){return expired&&writes?200000000:0;}
static int xSemaphoreTake(int mutex,int timeout){(void)mutex;(void)timeout;if(!mutex_free)return 0;mutex_free=0;return 1;}
static void xSemaphoreGive(int mutex){(void)mutex;assert(!mutex_free);mutex_free=1;}
#define pdTRUE 1
static void xTaskNotifyGive(int task){assert(task==1);++notified;}
static size_t httpd_req_get_hdr_value_len(httpd_req_t *r,const char *name){(void)name;return r->key?strlen(r->key):0;}
static int httpd_req_get_hdr_value_str(httpd_req_t *r,const char *name,char *dst,size_t cap){
 const char *s=!strcmp(name,"X-Update-Key")?r->key:r->type;
 if(!s||strlen(s)>=cap)return ESP_FAIL;
 strcpy(dst,s);return ESP_OK;
}
static int httpd_req_recv(httpd_req_t *r,char *dst,size_t max){
 if(r->offset>=r->available)return -1;
 size_t n=r->available-r->offset;if(n>max)n=max;if(n>r->fragment)n=r->fragment;
 memcpy(dst,r->data+r->offset,n);r->offset+=n;return (int)n;
}
static void httpd_resp_set_status(httpd_req_t *r,const char *s){(void)r;snprintf(status,sizeof(status),"%s",s);}
static void httpd_resp_set_type(httpd_req_t *r,const char *s){(void)r;assert(!strcmp(s,"application/json"));}
static void httpd_resp_set_hdr(httpd_req_t *r,const char *a,const char *b){(void)r;(void)a;(void)b;}
static int httpd_resp_sendstr(httpd_req_t *r,const char *s){(void)r;snprintf(response,sizeof(response),"%s",s);return fail_send?ESP_FAIL:ESP_OK;}
static int esp_ota_begin(const esp_partition_t *p,unsigned size,esp_ota_handle_t *h){
 assert(p==&next&&p->address!=running.address&&size==OTA_WITH_SEQUENTIAL_WRITES);
 ++begun;*h=9;return fail_begin?ESP_FAIL:ESP_OK;
}
static int esp_ota_write(esp_ota_handle_t h,const void *p,size_t n){
 assert(h==9);++writes;if(writes==fail_write)return ESP_FAIL;
 assert(stored+n<=sizeof(flash));memcpy(flash+stored,p,n);stored+=n;return ESP_OK;
}
static int esp_ota_end(esp_ota_handle_t h){assert(h==9);++ended;return fail_end?ESP_FAIL:ESP_OK;}
static int esp_ota_abort(esp_ota_handle_t h){assert(h==9);++aborted;return ESP_OK;}
static int esp_ota_set_boot_partition(const esp_partition_t *p){assert(p==&next);assert(ended&&!fail_end);++selected;return fail_select?ESP_FAIL:ESP_OK;}
'''
cases = r'''
static uint8_t image[6000];
static void u32(uint8_t *p,uint32_t n){for(unsigned i=0;i<4;++i)p[i]=(uint8_t)(n>>(8*i));}
static httpd_req_t reset(void){
 enabled=true;pending_verify=false;busy=false;mutex_free=1;
 begun=writes=ended=aborted=selected=notified=fail_begin=fail_write=fail_end=fail_select=expired=fail_send=0;
 stored=0;strcpy(status,"200 OK");response[0]=0;
 memset(upload_key,'a',64);upload_key[64]=0;memset(image,0,sizeof(image));
 image[0]=0xe9;image[1]=4;image[12]=0x12;image[23]=1;image[15]=44;image[16]=1;
 u32(image+28,288);u32(image+32,0xabcd5432);memcpy(image+80,"pico_time_p4",13);
 memcpy(image+288,"PICO_TIME_P4_OTA",16);u32(image+304,1);u32(image+308,1);u32(image+312,1);
 return (httpd_req_t){sizeof(image),0,29,sizeof(image),image,upload_key,"application/octet-stream"};
}
static void no_selection(void){assert(!selected&&!notified&&!busy&&mutex_free);}
int main(void){
 httpd_req_t r=reset();r.key=NULL;assert(update_post(&r)==ESP_FAIL);assert(!begun&&!r.offset);assert(!strncmp(status,"401",3));no_selection();
 r=reset();enabled=false;assert(update_post(&r)==ESP_FAIL);assert(!begun);no_selection();
 r=reset();pending_verify=true;assert(update_post(&r)==ESP_FAIL);assert(!begun);no_selection();
 r=reset();r.type="multipart/form-data";assert(update_post(&r)==ESP_FAIL);assert(!begun);no_selection();
 r=reset();r.content_len=P4_UPDATE_SLOT_SIZE+1;assert(update_post(&r)==ESP_FAIL);assert(!begun&&!r.offset);no_selection();
 r=reset();r.content_len=200;assert(update_post(&r)==ESP_FAIL);assert(!begun);no_selection();
 r=reset();u32(image+308,0);assert(update_post(&r)==ESP_FAIL);assert(!begun);no_selection();
 r=reset();image[12]=0;assert(update_post(&r)==ESP_FAIL);assert(!begun);no_selection();
 r=reset();image[17]=45;image[18]=1;assert(update_post(&r)==ESP_FAIL);assert(!begun);no_selection();
 r=reset();r.available=100;assert(update_post(&r)==ESP_FAIL);assert(!begun&&!aborted);no_selection();
 r=reset();r.available=500;assert(update_post(&r)==ESP_FAIL);assert(begun==1&&aborted==1&&!ended);no_selection();
 r=reset();expired=1;assert(update_post(&r)==ESP_FAIL);assert(begun==1&&aborted==1);no_selection();
 r=reset();fail_begin=1;assert(update_post(&r)==ESP_FAIL);assert(begun==1&&!aborted&&!writes);no_selection();
 for(int n=1;n<=2;++n){r=reset();fail_write=n;assert(update_post(&r)==ESP_FAIL);assert(aborted==1&&!ended);no_selection();}
 r=reset();fail_end=1;assert(update_post(&r)==ESP_FAIL);assert(ended==1&&!aborted);no_selection();
 r=reset();fail_select=1;assert(update_post(&r)==ESP_FAIL);assert(selected==1&&!notified&&!busy&&mutex_free);
 for(size_t fragment=1;fragment<=4096;fragment*=8){
  r=reset();r.fragment=fragment;assert(update_post(&r)==ESP_OK);
  assert(begun==1&&ended==1&&selected==1&&notified==1&&!aborted&&busy&&mutex_free);
  assert(stored==sizeof(image)&&!memcmp(flash,image,sizeof(image))&&r.offset==r.content_len);
  assert(strstr(response,"rebooting"));
  r.offset=0;assert(update_post(&r)==ESP_FAIL);assert(begun==1&&notified==1); /* no second write before restart */
 }
 r=reset();fail_send=1;assert(update_post(&r)==ESP_FAIL);assert(selected==1&&notified==1); /* already committed: still reboot */
 puts("P4 actual upload handler: authentication, fragmented TCP, exact streaming, interruption/flash failures, compatibility and reboot gating passed");
}
'''
with tempfile.TemporaryDirectory(prefix='p4-update-test-') as folder:
    c = Path(folder) / 'test.c'
    c.write_text(prelude + reject + auth + handler + cases)
    for flags in [[], ['-fsanitize=address,undefined', '-fno-sanitize-recover=all']]:
        exe = str(Path(folder) / 'test')
        subprocess.run(['cc', '-std=c11', '-Wall', '-Wextra', '-Werror', *flags,
                        '-I'+str(root/'esp32_p4_ntp/main'), str(c),
                        str(root/'esp32_p4_ntp/main/p4_update.c'), '-o', exe], check=True)
        subprocess.run([exe], check=True)
