#pragma once
#include "esp_eth.h"
#include "esp_netif.h"
#include "p4_net_time.h"

/* Call after attaching normal netif glue, before starting Ethernet. */
esp_err_t p4_hwntp_init(esp_eth_handle_t eth,esp_eth_mac_t *mac,esp_netif_t *netif,uint64_t (*now)(void));
/* SDK-reported increment. Zero means unavailable. */
uint32_t p4_hwntp_timestamp_resolution_ns(void);
void p4_hwntp_set_ip(uint32_t network_order_ip);
bool p4_hwntp_receive(p4_net_request_t *request);
bool p4_hwntp_map(uint64_t mac_ns,uint64_t *system_ns,uint64_t *bound_ns);
void p4_hwntp_refresh(void);
uint64_t p4_hwntp_cross_observe(p4_clock_map_t *map);
esp_err_t p4_hwntp_send(const p4_net_request_t *request,const uint8_t reply[48],uint64_t *tx_mac_ns);
void p4_hwntp_record(bool rx,bool tx,bool fallback,bool fault,uint32_t basic,uint32_t interleaved);
p4_net_stats_t p4_hwntp_stats(void);
