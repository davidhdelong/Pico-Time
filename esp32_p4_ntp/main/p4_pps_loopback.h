#pragma once
#include <stdbool.h>
#include <stdint.h>
#include "esp_eth_mac.h"

typedef struct {
    bool active;
    bool phase_valid;
    uint32_t resolution_hz;
    uint32_t gps_edges;
    uint32_t emac_edges;
    int64_t phase_ns;
    uint32_t gps_capture_age_us;
    int32_t rate_error_ppb;
    int32_t applied_ppb;
    uint32_t adjustments;
    uint32_t adjustment_errors;
    bool startup_aligned;
    bool steering;
} p4_pps_loopback_t;

void p4_pps_loopback_start(esp_eth_mac_t *mac);
#if P4_PRECISION_PTP
void p4_pps_steer_start(esp_eth_mac_t *mac, bool (*trusted)(void));
#endif
p4_pps_loopback_t p4_pps_loopback_snapshot(void);
