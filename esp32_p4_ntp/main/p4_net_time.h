#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define P4_NET_PAYLOAD_MAX 512u
#define P4_NET_FRAME_MAX (14u+20u+8u+48u)
typedef struct {
    uint8_t peer_mac[6], local_mac[6], peer_ip[4], local_ip[4];
    uint16_t peer_port, length;
    uint8_t payload[P4_NET_PAYLOAD_MAX];
    uint64_t rx_mac_ns, rx_software_ns;
} p4_net_request_t;
/* Only complete, checksummed, unicast IPv4/UDP NTP requests are intercepted.
 * Everything else remains owned by the normal IP stack. */
bool p4_net_parse(const uint8_t *frame,size_t length,const uint8_t mac[6],
                  const uint8_t ip[4],p4_net_request_t *request);
size_t p4_net_response(const p4_net_request_t *request,const uint8_t payload[48],
                       uint16_t id,uint8_t frame[P4_NET_FRAME_MAX]);

typedef struct {uint64_t mac_ns, system_ns, bound_ns;} p4_cross_stamp_t;
#define P4_MAP_SAMPLES 32u
#define P4_MAC_BRACKET_MAX_NS 20000u
#define P4_MAC_BRACKET_ALLOWANCE_NS 250u
typedef struct {
    p4_cross_stamp_t a,b,history[P4_MAP_SAMPLES];
    unsigned count,next,outliers;
    uint32_t rejected,resets;
    bool have,valid;
    double rate,intercept_ns,mean_x,sxx,residual_ns;
} p4_clock_map_t;
bool p4_mac_read_pair_valid(uint64_t first, uint64_t next, uint64_t bracket_ns, uint32_t increment_ns);
bool p4_clock_map_observe(p4_clock_map_t *map,uint64_t mac_ns,uint64_t before,uint64_t after);
typedef enum { P4_MAP_OK, P4_MAP_UNAVAILABLE, P4_MAP_FUTURE } p4_map_result_t;
p4_map_result_t p4_clock_map_convert_event(const p4_clock_map_t *map,uint64_t mac_ns,uint64_t now,
                                           uint64_t *system_ns,uint64_t *bound_ns);
bool p4_clock_map_convert(const p4_clock_map_t *map,uint64_t mac_ns,uint64_t now,
                           uint64_t *system_ns,uint64_t *bound_ns);
typedef struct {
    bool supported,enabled,map_valid;
    uint64_t map_bound_ns;
    uint32_t hw_rx,hw_tx,fallbacks,faults,queue_drops,basic,interleaved;
    uint32_t map_samples,map_rejected,map_resets;
    double map_residual_ns;
} p4_net_stats_t;
