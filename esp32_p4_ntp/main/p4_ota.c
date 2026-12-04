#include "p4_ota.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdatomic.h>
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "freertos/semphr.h"
#include "bootloader_random.h"
#include "esp_app_desc.h"
#include "esp_app_format.h"
#include "esp_chip_info.h"
#include "esp_log.h"
#include "esp_ota_ops.h"
#include "esp_random.h"
#include "esp_system.h"
#include "esp_timer.h"
#include "nvs.h"
#include "nvs_flash.h"

_Static_assert(sizeof(esp_image_header_t)+sizeof(esp_image_segment_header_t)+sizeof(esp_app_desc_t)==288,
               "Update prefix must match IDF image layout");
_Static_assert(sizeof(p4_update_identity_t)==32,"Update identity layout");
const p4_update_identity_t p4_ota_identity
    __attribute__((used,section(".rodata_custom_desc"),aligned(4))) = {
    .magic={'P','I','C','O','_','T','I','M','E','_','P','4','_','O','T','A'},.schema=1,.receiver=P4_GNSS_UBX,.layout=P4_UPDATE_LAYOUT
};

static const char *TAG="p4-update";
static char upload_key[P4_UPDATE_KEY_SIZE+1];
static SemaphoreHandle_t update_mutex;
static TaskHandle_t supervisor;
static uint32_t live_tasks;
static _Atomic bool enabled,busy,pending_verify;

static const char *update_page=
    "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'>"
    "<title>ESP32-P4 Time · Firmware update</title><style>body{font:16px system-ui;max-width:42em;margin:3em auto;padding:1em;background:#101820;color:#eef5fa}"
    "label{display:block;margin:1em 0}input,button{font:inherit}a{color:#8bd5ff}</style>"
    "<a href=/>Dashboard</a><h1>Firmware update</h1><p id=info>Loading device information…</p>"
    "<p>Choose the application .bin for this device. The update keeps the previous firmware for rollback. Time service will pause during reboot.</p>"
    "<p>Use a trusted local network. Get the persistent update key with the USB serial command <code>update-key</code>.</p>"
    "<form id=form><label>Application firmware <input id=image type=file accept=.bin required></label>"
    "<label>Update key <input id=key type=password autocomplete=off minlength=64 maxlength=64 required></label>"
    "<button id=send disabled>Upload and restart</button></form><p id=result role=status></p><script>"
    "const el=id=>document.getElementById(id);let limit=0;"
    "fetch('/api/update',{cache:'no-store'}).then(r=>{if(!r.ok)throw Error('Cannot read update status');return r.json()}).then(d=>{"
    "limit=d.max_image_bytes;el('info').textContent=d.receiver+' · firmware '+d.version+' · slot '+d.slot+(d.pending_verify?' · startup checks pending':'');"
    "el('send').disabled=!d.enabled||d.busy||d.pending_verify;}).catch(e=>el('info').textContent=e.message);"
    "el('form').addEventListener('submit',async e=>{e.preventDefault();const file=el('image').files[0];"
    "if(!file||!limit||file.size>limit){el('result').textContent='Choose an application image within the device size limit';return}"
    "el('send').disabled=true;el('result').textContent='Uploading…';const xhr=new XMLHttpRequest();"
    "xhr.open('POST','/api/update');xhr.timeout=125000;xhr.setRequestHeader('Content-Type','application/octet-stream');"
    "xhr.setRequestHeader('X-Update-Key',el('key').value.trim());el('key').value='';"
    "xhr.upload.onprogress=e=>{if(e.lengthComputable)el('result').textContent='Uploading '+Math.round(100*e.loaded/e.total)+'%'};"
    "xhr.onload=()=>{let d;try{d=JSON.parse(xhr.responseText)}catch(e){d={error:'Unexpected update response'}}"
    "el('result').textContent=xhr.status===200?'Image verified. Restarting; reopen the dashboard in about 30 seconds.':d.error||'Update rejected';"
    "if(xhr.status!==200)el('send').disabled=false;};"
    "xhr.onerror=xhr.ontimeout=()=>{el('result').textContent='Connection lost. Check the dashboard before retrying.';el('send').disabled=false};"
    "xhr.send(file);});</script></html>";

void p4_ota_heartbeat(unsigned task) { __atomic_fetch_or(&live_tasks,task,__ATOMIC_RELAXED); }
void p4_ota_print_key(void) {
    if (enabled) printf("P4 update key: %s\n",upload_key);
    else printf("P4 updates disabled: key storage unavailable\n");
    fflush(stdout);
}
static void update_supervisor(void *arg) {
    (void)arg;
    unsigned seconds=0;
    for (;;) {
        if (ulTaskNotifyTake(pdTRUE,pdMS_TO_TICKS(1000))) {
            vTaskDelay(pdMS_TO_TICKS(1500));esp_restart();
        }
        ++seconds;
        if (seconds==10) __atomic_store_n(&live_tasks,0,__ATOMIC_RELAXED);
        if (seconds==20 && pending_verify) {
            bool healthy=enabled && (__atomic_load_n(&live_tasks,__ATOMIC_RELAXED)&P4_UPDATE_ALL_LIVE)==P4_UPDATE_ALL_LIVE;
            if (healthy && esp_ota_mark_app_valid_cancel_rollback()==ESP_OK) {
                __atomic_store_n(&pending_verify,false,__ATOMIC_RELAXED);
                ESP_LOGI(TAG,"Startup task checks passed; update confirmed");
            } else {
                __atomic_store_n(&enabled,false,__ATOMIC_RELAXED);
                ESP_LOGE(TAG,"Startup task checks failed; rolling back");
                esp_err_t err=esp_ota_mark_app_invalid_rollback_and_reboot();
                ESP_LOGE(TAG,"Rollback could not reboot: %s",esp_err_to_name(err));
            }
        }
    }
}
void p4_ota_init(void) {
    const esp_partition_t *running=esp_ota_get_running_partition();esp_ota_img_states_t state;
    pending_verify=running && esp_ota_get_state_partition(running,&state)==ESP_OK && state==ESP_OTA_IMG_PENDING_VERIFY;
    update_mutex=xSemaphoreCreateMutex();
    if (!update_mutex || nvs_flash_init()!=ESP_OK) return;
    nvs_handle_t store;
    if (nvs_open("p4_ota",NVS_READWRITE,&store)!=ESP_OK) return;
    uint8_t secret[32];size_t size=sizeof(secret);
    esp_err_t err=nvs_get_blob(store,"upload_key",secret,&size);
    if (err==ESP_ERR_NVS_NOT_FOUND) {
        /* ADC and radio are unused and not initialized yet. */
        bootloader_random_enable();esp_fill_random(secret,sizeof(secret));bootloader_random_disable();
        err=nvs_set_blob(store,"upload_key",secret,sizeof(secret));
        if (err==ESP_OK) err=nvs_commit(store);
    }
    nvs_close(store);
    if (err!=ESP_OK || size!=sizeof(secret)) return;
    for (size_t i=0;i<sizeof(secret);++i) snprintf(upload_key+2*i,3,"%02x",secret[i]);
    memset(secret,0,sizeof(secret));
    enabled=true;
}
static esp_err_t reject(httpd_req_t *req,const char *status,const char *why) {
    char body[200];snprintf(body,sizeof(body),"{\"error\":\"%s\"}",why);
    httpd_resp_set_status(req,status);httpd_resp_set_type(req,"application/json");
    httpd_resp_set_hdr(req,"Connection","close");httpd_resp_set_hdr(req,"Cache-Control","no-store");
    httpd_resp_sendstr(req,body);
    /* Some rejected requests still have unread bodies. Close rather than parse
     * those bytes as a second request on a reused HTTP connection. */
    return ESP_FAIL;
}
static esp_err_t update_info(httpd_req_t *req) {
    const esp_partition_t *running=esp_ota_get_running_partition(),*next=esp_ota_get_next_update_partition(NULL);
    char body[320];
    snprintf(body,sizeof(body),"{\"enabled\":%s,\"busy\":%s,\"pending_verify\":%s,\"receiver\":\"%s\","
        "\"version\":\"%s\",\"slot\":\"%s\",\"max_image_bytes\":%lu,\"rollback_enabled\":true}",
        enabled&&supervisor&&next?"true":"false",busy?"true":"false",pending_verify?"true":"false",
        P4_GNSS_UBX?"UBX":"L76K",esp_app_get_description()->version,running?running->label:"unknown",
        (unsigned long)(next?next->size:0));
    httpd_resp_set_type(req,"application/json");httpd_resp_set_hdr(req,"Cache-Control","no-store");
    return httpd_resp_sendstr(req,body);
}
static esp_err_t update_get(httpd_req_t *req) {
    httpd_resp_set_type(req,"text/html; charset=utf-8");httpd_resp_set_hdr(req,"Cache-Control","no-store");
    httpd_resp_set_hdr(req,"X-Frame-Options","DENY");
    return httpd_resp_sendstr(req,update_page);
}
bool p4_ota_authenticated(httpd_req_t *req) {
    char key[P4_UPDATE_KEY_SIZE + 1];
    size_t len = httpd_req_get_hdr_value_len(req, "X-Update-Key");
    return enabled && len == P4_UPDATE_KEY_SIZE &&
        httpd_req_get_hdr_value_str(req, "X-Update-Key", key, sizeof(key)) == ESP_OK &&
        p4_update_key_matches(upload_key, key, len);
}
static esp_err_t update_post(httpd_req_t *req) {
    if (!enabled || !supervisor || pending_verify)
        return reject(req,"503 Service Unavailable","Updates unavailable or startup checks pending");
    if (!p4_ota_authenticated(req))
        return reject(req,"401 Unauthorized","Invalid update key");
    char type[48];
    if (httpd_req_get_hdr_value_str(req,"Content-Type",type,sizeof(type))!=ESP_OK || strcmp(type,"application/octet-stream"))
        return reject(req,"415 Unsupported Media Type","Send application/octet-stream");
    const esp_partition_t *next=esp_ota_get_next_update_partition(NULL),*running=esp_ota_get_running_partition();
    if (!next || !running || next->address==running->address)
        return reject(req,"503 Service Unavailable","No inactive update slot");
    if (req->content_len>next->size) return reject(req,"413 Content Too Large","Image exceeds update slot");
    if (req->content_len<P4_UPDATE_PREFIX_SIZE+33u) return reject(req,"400 Bad Request","Image is too short");
    if (xSemaphoreTake(update_mutex,0)!=pdTRUE) return reject(req,"409 Conflict","Update already in progress");
    if (busy) {xSemaphoreGive(update_mutex);return reject(req,"409 Conflict","Restart is pending");}
    __atomic_store_n(&busy,true,__ATOMIC_RELAXED);
    uint8_t *buffer=malloc(4096);esp_ota_handle_t handle=0;bool opened=false;
    const char *error=NULL;const char *status="400 Bad Request";size_t got=0;
    int64_t deadline=esp_timer_get_time()+120000000LL;
    if (!buffer) {error="Not enough memory";status="503 Service Unavailable";goto failed;}
    /* TCP fragmentation must not affect prefix validation. */
    while (got<P4_UPDATE_PREFIX_SIZE) {
        int n=httpd_req_recv(req,(char *)buffer+got,P4_UPDATE_PREFIX_SIZE-got);
        if (n<=0 || esp_timer_get_time()>deadline) {error="Incomplete image header";goto failed;}
        got+=(size_t)n;
    }
    esp_chip_info_t chip;esp_chip_info(&chip);
    error=p4_update_check(buffer,got,req->content_len,next->size,P4_GNSS_UBX,chip.revision);
    if (error) goto failed;
    if (esp_ota_begin(next,OTA_WITH_SEQUENTIAL_WRITES,&handle)!=ESP_OK) {error="Could not start update";status="500 Internal Server Error";goto failed;}
    opened=true;
    if (esp_ota_write(handle,buffer,got)!=ESP_OK) {error="Flash write failed";status="500 Internal Server Error";goto failed;}
    while (got<req->content_len) {
        size_t remaining=req->content_len-got;
        int n=httpd_req_recv(req,(char *)buffer,remaining<4096?remaining:4096);
        if (n<=0 || esp_timer_get_time()>deadline) {error="Upload interrupted or timed out";goto failed;}
        got+=(size_t)n;
        if (esp_ota_write(handle,buffer,(size_t)n)!=ESP_OK) {error="Flash write failed";status="500 Internal Server Error";goto failed;}
    }
    esp_err_t err=esp_ota_end(handle);opened=false;
    if (err!=ESP_OK) {error="Image checksum or validation failed";goto failed;}
    if (esp_ota_set_boot_partition(next)!=ESP_OK) {error="Could not select verified image";status="500 Internal Server Error";goto failed;}
    free(buffer);xSemaphoreGive(update_mutex);
    httpd_resp_set_type(req,"application/json");httpd_resp_set_hdr(req,"Cache-Control","no-store");
    err=httpd_resp_sendstr(req,"{\"ok\":true,\"rebooting\":true}");
    xTaskNotifyGive(supervisor);return err;
failed:
    if (opened) esp_ota_abort(handle);
    free(buffer);__atomic_store_n(&busy,false,__ATOMIC_RELAXED);xSemaphoreGive(update_mutex);
    return reject(req,status,error);
}
esp_err_t p4_ota_register(httpd_handle_t server) {
    httpd_uri_t page={.uri="/update",.method=HTTP_GET,.handler=update_get};
    httpd_uri_t info={.uri="/api/update",.method=HTTP_GET,.handler=update_info};
    httpd_uri_t post={.uri="/api/update",.method=HTTP_POST,.handler=update_post};
    esp_err_t err=httpd_register_uri_handler(server,&page);if (err!=ESP_OK) return err;
    err=httpd_register_uri_handler(server,&info);if (err!=ESP_OK) return err;
    err=httpd_register_uri_handler(server,&post);if (err!=ESP_OK) return err;
    if (xTaskCreate(update_supervisor,"update-check",4096,NULL,3,&supervisor)!=pdPASS) return ESP_ERR_NO_MEM;
    return ESP_OK;
}
