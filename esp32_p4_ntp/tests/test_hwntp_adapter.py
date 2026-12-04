"""Test actual Ethernet callbacks with fake driver/queue ownership boundaries."""
from pathlib import Path
import subprocess
import tempfile

root=Path(__file__).resolve().parents[2]
source=(root/'esp32_p4_ntp/main/p4_hwntp.c').read_text()
input_callback=source[source.index('static esp_err_t input('):source.index('esp_err_t p4_hwntp_init(')]
send=source[source.index('esp_err_t p4_hwntp_send('):source.index('void p4_hwntp_record(')]
prelude=r'''
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>
#include "p4_net_time.h"
#define SOC_EMAC_IEEE1588V2_SUPPORTED 1
#define ESP_OK 0
#define ESP_FAIL -1
#define ESP_ERR_INVALID_STATE -2
#define pdTRUE 1
#define portENTER_CRITICAL(x) ((void)(x))
#define portEXIT_CRITICAL(x) ((void)(x))
typedef int esp_err_t;
typedef int esp_eth_handle_t;
typedef struct {uint32_t seconds,nanoseconds;} eth_mac_time_t;
static uint32_t local_ip;static uint8_t local_mac[6]={2,1,2,3,4,5};
static int requests=1,network=2,ethernet=3,stats_mux;
static bool enabled=true,queue_full,send_error;
static p4_net_stats_t statistics;
static p4_net_request_t queued;
static unsigned forwarded,frees,sends,ptp_packets;static uint16_t packet_id;
static uint8_t wire[P4_NET_FRAME_MAX];
static bool p4_ptp_ingest(const uint8_t *frame,uint32_t length,const void *ts){
 if(length < 14 || frame[12]!=0x88 || frame[13]!=0xf7)return false;
 assert(ts);++ptp_packets;return true;
}
static uint64_t clock_now(void){return 123456789;}
static int xQueueSend(int queue,const void *data,int timeout){assert(queue==1&&timeout==0);queued=*(const p4_net_request_t *)data;return !queue_full;}
static void release(void *buffer){++frees;free(buffer);}
#define free release
static esp_err_t esp_netif_receive(int net,void *buffer,uint32_t length,void *info){
 assert(net==2&&length>=90&&!info);++forwarded;free(buffer);return ESP_OK;
}
static int esp_eth_transmit_ctrl_vargs(int eth,void *info,unsigned argc,...){
 assert(eth==3&&argc==2);va_list a;va_start(a,argc);uint8_t *frame=va_arg(a,uint8_t *);uint32_t len=va_arg(a,uint32_t);va_end(a);
 assert(len==P4_NET_FRAME_MAX);memcpy(wire,frame,len);++sends;
 eth_mac_time_t *t=info;t->seconds=4;t->nanoseconds=500;return send_error?ESP_FAIL:ESP_OK;
}
'''
cases=r'''
int main(void){
 p4_net_request_t reversed={.peer_mac={2,1,2,3,4,5},.local_mac={2,6,7,8,9,10},.peer_ip={10,1,2,3},.local_ip={10,1,2,4},.peer_port=123};
 memcpy(&local_ip,reversed.peer_ip,4);uint8_t payload[48]={0x23};uint8_t original[P4_NET_FRAME_MAX];
 p4_net_response(&reversed,payload,1,original);eth_mac_time_t ts={2,345};
 uint8_t *frame=malloc(sizeof(original));memcpy(frame,original,sizeof(original));
 assert(input(ethernet,frame,sizeof(original),NULL,&ts)==ESP_OK);
 assert(!forwarded&&frees==1&&queued.rx_mac_ns==2000000345ULL&&queued.rx_software_ns==123456789);
 queue_full=true;frame=malloc(sizeof(original));memcpy(frame,original,sizeof(original));
 assert(input(ethernet,frame,sizeof(original),NULL,&ts)==ESP_OK);
 assert(forwarded==1&&frees==2&&statistics.queue_drops==1); /* Only normal stack owns the fallback. */
 queue_full=false;local_ip=0;frame=malloc(sizeof(original));memcpy(frame,original,sizeof(original));
 assert(input(ethernet,frame,sizeof(original),NULL,&ts)==ESP_OK&&forwarded==2&&frees==3);
 memcpy(&local_ip,reversed.peer_ip,4);uint64_t tx;
 assert(p4_hwntp_send(&queued,payload,&tx)==ESP_OK&&tx==4000000500ULL&&sends==1);
 assert(!memcmp(wire,queued.peer_mac,6)&&!memcmp(wire+6,queued.local_mac,6));
 send_error=true;assert(p4_hwntp_send(&queued,payload,&tx)==ESP_FAIL&&tx==0);
 local_ip=0;assert(p4_hwntp_send(&queued,payload,&tx)==ESP_ERR_INVALID_STATE&&sends==2);
 memcpy(&local_ip,reversed.peer_ip,4);local_ip^=1;
 assert(p4_hwntp_send(&queued,payload,&tx)==ESP_ERR_INVALID_STATE&&sends==2);
 frame=calloc(1,60);frame[12]=0x88;frame[13]=0xf7;
 assert(input(ethernet,frame,60,NULL,&ts)==ESP_OK&&ptp_packets==1&&frees==4&&forwarded==2);
 puts("P4 actual Ethernet adapter: copied RX timestamp, buffer ownership, queue fallback, TX capture/error and IP-change guard passed");
}
'''
with tempfile.TemporaryDirectory(prefix='p4-hwntp-test-') as folder:
    c=Path(folder)/'test.c';c.write_text(prelude+input_callback+send+cases)
    for flags in [[],['-fsanitize=address,undefined','-fno-sanitize-recover=all']]:
        exe=str(Path(folder)/'test')
        subprocess.run(['cc','-std=c11','-Wall','-Wextra','-Werror',*flags,
                        '-I'+str(root/'esp32_p4_ntp/main'),str(c),
                        str(root/'esp32_p4_ntp/main/p4_net_time.c'),'-lm','-o',exe],check=True)
        subprocess.run([exe],check=True)
