#pragma once
#include "esp_eth.h"
#include "esp_http_server.h"
#include "p4_ptp_core.h"

typedef struct {
    p4_clock_view_t view;
    uint64_t last_pps_ns, last_gnss_ns, rejected;
    int64_t gnss_epoch, phase_ns, filtered_ns;
    int32_t raw_ppb;
    bool calendar_conflict, phase_valid;
} p4_ptp_reference_t;

void p4_ptp_init(esp_eth_handle_t eth, bool supported,
                 uint64_t (*now)(void), p4_ptp_reference_t (*reference)(void));
/* Called by the existing Ethernet RX task, never from an ISR. */
bool p4_ptp_ingest(const uint8_t *frame, uint32_t length, const void *hardware_timestamp);
void p4_ptp_link(bool up);
bool p4_ptp_observe_leap(const uint8_t *payload, size_t length, int64_t utc);
bool p4_ptp_enabled(void);
int32_t p4_ptp_pps_compensation(void);
unsigned p4_ptp_ntp_leap(void);
esp_err_t p4_ptp_register(httpd_handle_t server);
