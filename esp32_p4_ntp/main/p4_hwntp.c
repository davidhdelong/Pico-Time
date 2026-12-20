#include "p4_hwntp.h"
#include "p4_ptp.h"
#include <stdlib.h>
#include <string.h>
#include "driver/gpio.h"
#include "freertos/FreeRTOS.h"
#include "freertos/queue.h"
#include "esp_eth_mac_esp.h"
#include "soc/soc_caps.h"
#if P4_PRECISION_PTP
#include "hal/emac_ll.h"
#endif

static esp_eth_handle_t ethernet;
static esp_eth_mac_t *ethernet_mac;
static esp_netif_t *network;
static QueueHandle_t requests;
static uint64_t (*clock_now)(void);
static uint8_t local_mac[6];
static uint32_t local_ip;
static bool enabled;
static uint32_t timestamp_resolution_ns;
/* The NTP worker exclusively owns the affine model and TX operations. */
static p4_clock_map_t clock_map;
static uint64_t last_refresh,map_snapshot_ns;
static uint16_t packet_id;
static portMUX_TYPE stats_mux=portMUX_INITIALIZER_UNLOCKED;
static p4_net_stats_t statistics;

void p4_hwntp_set_ip(uint32_t ip){__atomic_store_n(&local_ip,ip,__ATOMIC_RELAXED);}
static esp_err_t input(esp_eth_handle_t eth,uint8_t *buffer,uint32_t length,void *priv,void *info){
    (void)eth;(void)priv;
    if(p4_ptp_ingest(buffer,length,info)){free(buffer);return ESP_OK;}
    uint32_t ip=__atomic_load_n(&local_ip,__ATOMIC_RELAXED);
    p4_net_request_t r;
    if(ip&&p4_net_parse(buffer,length,local_mac,(const uint8_t *)&ip,&r)){
        r.rx_software_ns=clock_now();
#if SOC_EMAC_IEEE1588V2_SUPPORTED
        if(info){const eth_mac_time_t *t=info;if(t->nanoseconds<1000000000u)r.rx_mac_ns=(uint64_t)t->seconds*1000000000ULL+t->nanoseconds;}
#else
        (void)info;
#endif
        if(xQueueSend(requests,&r,0)==pdTRUE){free(buffer);return ESP_OK;}
        portENTER_CRITICAL(&stats_mux);++statistics.queue_drops;portEXIT_CRITICAL(&stats_mux);
        /* Queue pressure falls back to the normal UDP stack, once only. */
    }
    return esp_netif_receive(network,buffer,length,NULL);
}
esp_err_t p4_hwntp_init(esp_eth_handle_t eth,esp_eth_mac_t *mac,esp_netif_t *netif,uint64_t (*now)(void)){
    ethernet=eth;ethernet_mac=mac;network=netif;clock_now=now;
#if SOC_EMAC_IEEE1588V2_SUPPORTED
    statistics.supported=true;
    requests=xQueueCreate(16,sizeof(p4_net_request_t));if(!requests)return ESP_ERR_NO_MEM;
    esp_err_t err=esp_eth_ioctl(eth,ETH_CMD_G_MAC_ADDR,local_mac);if(err!=ESP_OK){vQueueDelete(requests);requests=NULL;return err;}
    eth_mac_ptp_config_t config=ETH_MAC_ESP_PTP_DEFAULT_CONFIG();
    config.roll_type=ETH_PTP_DIGITAL_ROLLOVER;config.required_accuracy_ns=50;
    err=esp_eth_mac_ptp_enable(mac,&config);if(err!=ESP_OK){vQueueDelete(requests);requests=NULL;return err;}
    /* Deliberately free-running: convert by measured cross timestamps. Do not
     * step a MAC clock while queued RX/TX timestamps still refer to it. */
    eth_mac_time_t start={.seconds=1,.nanoseconds=0};
    err=esp_eth_mac_set_ptp_time(mac,&start);
    if(err==ESP_OK)err=esp_eth_mac_enable_ts4all(mac,true);
    if(err==ESP_OK)err=esp_eth_update_input_path_info(eth,input,NULL);
    if(err!=ESP_OK){esp_eth_mac_ptp_disable(mac);vQueueDelete(requests);requests=NULL;return err;}
    timestamp_resolution_ns=esp_eth_mac_get_ts_resolution(mac);
    enabled=true;statistics.enabled=true;return ESP_OK;
#else
    (void)input;return ESP_ERR_NOT_SUPPORTED;
#endif
}
uint32_t p4_hwntp_timestamp_resolution_ns(void){return timestamp_resolution_ns;}
bool p4_hwntp_receive(p4_net_request_t *r){
    return enabled&&xQueueReceive(requests,r,pdMS_TO_TICKS(10))==pdTRUE;
}
uint64_t p4_hwntp_cross_observe(p4_clock_map_t *map){
#if SOC_EMAC_IEEE1588V2_SUPPORTED
    if(!enabled)return 0;
    uint64_t best=UINT64_MAX,before=0,after=0,mac=0;
    for (unsigned i = 0; i < 8; ++i) {
#if P4_PRECISION_PTP
        /* Digital rollover is selected at initialization. Bracket the
         * subsecond register alone and validate its epoch on both sides. */
        uint32_t seconds = emac_ll_get_ts_seconds_val(&EMAC_PTP);
        uint64_t a = clock_now();
        uint32_t ns = emac_ll_get_ts_sub_seconds_val(&EMAC_PTP);
        uint64_t b = clock_now();
        if (seconds != emac_ll_get_ts_seconds_val(&EMAC_PTP) || ns >= 1000000000u)
            continue;
        if (b < a || b-a >= best || b-a > P4_MAC_BRACKET_MAX_NS) continue;
        best = b-a;
        before = a;
        after = b;
        mac = (uint64_t)seconds * 1000000000ULL + ns;
#else
        eth_mac_time_t first, confirmation;
        uint64_t a = clock_now();
        if (esp_eth_mac_get_ptp_time(ethernet_mac, &first) != ESP_OK) continue;
        uint64_t b = clock_now();
        if (b < a || b-a >= best || b-a > P4_MAC_BRACKET_MAX_NS) continue;
        /* The SDK reads seconds and subseconds separately. A second read can
         * detect a torn rollover without widening the retained bracket. */
        if (esp_eth_mac_get_ptp_time(ethernet_mac, &confirmation) != ESP_OK) continue;
        uint64_t confirmed_at = clock_now();
        if (confirmed_at < b || first.nanoseconds >= 1000000000u ||
            confirmation.nanoseconds >= 1000000000u) continue;
        uint64_t value = (uint64_t)first.seconds * 1000000000ULL + first.nanoseconds;
        uint64_t confirmed = (uint64_t)confirmation.seconds * 1000000000ULL + confirmation.nanoseconds;
        if (!p4_mac_read_pair_valid(value, confirmed, confirmed_at-a, timestamp_resolution_ns)) continue;
        best = b-a;
        before = a;
        after = b;
        mac = value;
#endif
    }
    if(best!=UINT64_MAX)p4_clock_map_observe(map,mac,before,after);
    return mac;
#else
    (void)map;
    return 0;
#endif
}
void p4_hwntp_refresh(void){
#if SOC_EMAC_IEEE1588V2_SUPPORTED
    if(!enabled)return;
    uint64_t now=clock_now();if(last_refresh&&now-last_refresh<250000000ULL)return;
    last_refresh=now;
    uint64_t mac=p4_hwntp_cross_observe(&clock_map);
    uint64_t value,bound=0;bool valid=p4_clock_map_convert(&clock_map,mac,clock_now(),&value,&bound);
    uint64_t observed=clock_now();
    portENTER_CRITICAL(&stats_mux);
    statistics.map_valid=valid;statistics.map_bound_ns=valid?bound:0;map_snapshot_ns=observed;
    statistics.map_samples=clock_map.count;statistics.map_rejected=clock_map.rejected;
    statistics.map_resets=clock_map.resets;statistics.map_residual_ns=clock_map.residual_ns;
    portEXIT_CRITICAL(&stats_mux);
#endif
}
bool p4_hwntp_map(uint64_t mac,uint64_t *system,uint64_t *bound){
    return mac&&p4_clock_map_convert(&clock_map,mac,clock_now(),system,bound);
}
esp_err_t p4_hwntp_send(const p4_net_request_t *r,const uint8_t reply[48],uint64_t *tx){
    uint8_t frame[P4_NET_FRAME_MAX];size_t size=p4_net_response(r,reply,++packet_id,frame);*tx=0;
    if(!enabled||__atomic_load_n(&local_ip,__ATOMIC_RELAXED)==0)return ESP_ERR_INVALID_STATE;
    uint32_t address;memcpy(&address,r->local_ip,4);
    if(address!=__atomic_load_n(&local_ip,__ATOMIC_RELAXED))return ESP_ERR_INVALID_STATE;
#if SOC_EMAC_IEEE1588V2_SUPPORTED
    eth_mac_time_t t={0};
    esp_err_t err=esp_eth_transmit_ctrl_vargs(ethernet,&t,2,frame,(uint32_t)size);
    if(err==ESP_OK&&t.nanoseconds<1000000000u)*tx=(uint64_t)t.seconds*1000000000ULL+t.nanoseconds;
    return err;
#else
    return esp_eth_transmit(ethernet,frame,size);
#endif
}
void p4_hwntp_record(bool rx,bool tx,bool fallback,bool fault,uint32_t basic,uint32_t interleaved){
    portENTER_CRITICAL(&stats_mux);
    statistics.hw_rx+=rx;statistics.hw_tx+=tx;statistics.fallbacks+=fallback;statistics.faults+=fault;
    statistics.basic=basic;statistics.interleaved=interleaved;
    portEXIT_CRITICAL(&stats_mux);
}
p4_net_stats_t p4_hwntp_stats(void){
    portENTER_CRITICAL(&stats_mux);p4_net_stats_t s=statistics;uint64_t observed=map_snapshot_ns;portEXIT_CRITICAL(&stats_mux);
    if(s.map_valid&&clock_now){uint64_t now=clock_now();if(now<observed||now-observed>1000000000ULL){s.map_valid=false;s.map_bound_ns=0;}}
    return s;
}
