#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include "p4_clock.h"

#define ESP_PTP 1
#include "ptp_upstream/ptpv2.h"
#undef ESP_PTP

#define P4_PTP_ETHERTYPE 0x88f7u
#define P4_PTP_PEERS 8u
#define P4_PTP_FRAME 128u
#define P4_PTP_MANAGEMENT 13u
#define P4_PTP_MANAGEMENT_REPLY_MAX 80u
#define P4_PTP_NS 1000000000ULL
#define P4_PTP_EVENT_MAX_AGE_NS 250000000ULL
#define P4_PTP_MODELS 16u
#define P4_PTP_MIN_EPOCH 1577836800LL
#define P4_PTP_MAX_EPOCH 7258118400LL
extern const uint8_t p4_ptp_multicast[6];

typedef struct {
    int32_t enabled, automatic, domain, priority1, priority2;
    int32_t log_sync, log_announce, announce_timeout, log_delay;
    int32_t antenna_ns, input_ns, tx_ns, rx_ns, holdover_s, max_error_ns;
    int32_t utc_offset;
    uint32_t utc_valid_until;
    int32_t minor_version;
} p4_ptp_config_t;

typedef struct {
    int64_t event_epoch, observed_epoch, valid_until;
    int16_t offset;
    int8_t change;
} p4_ptp_leap_t;
typedef struct {
    uint8_t identity[8], priority1, clock_class, accuracy, priority2;
    uint16_t variance, steps;
} p4_ptp_dataset_t;
typedef struct {
    p4_ptp_dataset_t dataset;
    uint8_t port[10];
    uint64_t last_ns, interval_ns;
    uint16_t sequence;
    uint8_t count;
} p4_ptp_peer_t;
typedef struct {
    p4_ptp_peer_t peers[P4_PTP_PEERS];
    uint32_t timeouts, drops;
} p4_ptp_election_t;
typedef struct {
    int64_t seconds;
    uint32_t nanoseconds;
} p4_ptp_stamp_t;

/* Only the PTP worker writes this timeline. A new view takes effect at
 * view.now_ns. Ordinary clock updates must never rewrite earlier intervals. */
typedef struct {
    p4_clock_view_t views[P4_PTP_MODELS];
    unsigned count, next;
    int utc_offset;
} p4_ptp_timeline_t;
void p4_ptp_publish_model(p4_ptp_timeline_t *timeline, const p4_clock_view_t *view, int utc_offset);
const p4_clock_view_t *p4_ptp_event_model(const p4_ptp_timeline_t *timeline,
                                        const p4_clock_view_t *current, uint64_t event, int utc_offset);

p4_ptp_config_t p4_ptp_defaults(void);
bool p4_ptp_config_valid(const p4_ptp_config_t *cfg);
bool p4_ptp_timels(const uint8_t *data, size_t size, int64_t utc, p4_ptp_leap_t *leap);
int p4_ptp_offset(const p4_ptp_config_t *cfg, const p4_ptp_leap_t *leap, int64_t utc);
int p4_ptp_leap_flag(const p4_ptp_leap_t *leap, int64_t utc);
bool p4_ptp_stamp(const p4_clock_view_t *view, uint64_t event_ns, int offset, p4_ptp_stamp_t *stamp);
void p4_ptp_identity(const uint8_t mac[6], uint8_t id[8]);
uint64_t p4_ptp_interval(int log);
uint16_t p4_ptp_get16(const uint8_t bytes[2]);
void p4_ptp_put16(uint8_t bytes[2], uint16_t value);
void p4_ptp_encode_stamp(uint8_t bytes[10], p4_ptp_stamp_t stamp);
bool p4_ptp_parse(const uint8_t *frame, size_t size, const uint8_t mac[6], uint8_t domain,
                  struct ptp_header_s *header);
void p4_ptp_header(struct ptp_header_s *header, uint8_t type, size_t size,
                   const p4_ptp_config_t *cfg, const uint8_t id[8], uint16_t seq);
void p4_ptp_announce(struct ptp_announce_s *msg, const p4_ptp_config_t *cfg,
                     const p4_ptp_dataset_t *dataset, uint16_t seq, int offset, unsigned flags, bool locked);
bool p4_ptp_foreign(p4_ptp_election_t *e, const struct ptp_announce_s *msg, uint64_t now,
                    uint8_t timeout, const uint8_t local[8]);
const p4_ptp_peer_t *p4_ptp_elect(p4_ptp_election_t *e, const p4_ptp_dataset_t *local,
                                  uint64_t now, uint8_t timeout);

/* Minimum locally qualified reference. Network roles are decided separately. */
typedef enum {INITIALIZING, ACQUIRING, GNSS_LOCKED, HOLDOVER, REACQUIRING, DEGRADED, FAULT} p4_ptp_state_t;
p4_ptp_state_t p4_ptp_select(bool valid, bool locked, bool rtc, bool had_lock,
    bool map_valid, bool date_conflict, bool frequency_warming_up, int offset, uint64_t bound_ns,
    uint32_t error_limit_ns, uint64_t holdover_age_ns, uint32_t holdover_s);
/* A qualified PPS anchor can refine, but never replace, the packet map. */
int32_t p4_ptp_anchor_step(int32_t applied, int64_t candidate, bool valid);
uint8_t p4_ptp_accuracy(p4_ptp_state_t state, uint64_t uncertainty_ns);

/* IEEE 1588-2008 portState values used by the local-only ordinary clock. */
typedef enum { P4_PTP_PORT_LISTENING = 4, P4_PTP_PORT_MASTER = 6, P4_PTP_PORT_PASSIVE = 7 } p4_ptp_port_state_t;
size_t p4_ptp_management_reply(const uint8_t *message, size_t length, const p4_ptp_config_t *cfg,
    const p4_ptp_dataset_t *local, p4_ptp_port_state_t port_state, int utc_offset, uint8_t flags,
    bool locked, uint8_t reply[P4_PTP_MANAGEMENT_REPLY_MAX]);
