#include "p4_ptp.h"

#include <errno.h>
#include <inttypes.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "esp_chip_info.h"
#include "esp_eth_mac_esp.h"
#include "esp_heap_caps.h"
#include "freertos/FreeRTOS.h"
#include "freertos/queue.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "nvs.h"
#include "soc/soc_caps.h"
#include "p4_hwntp.h"
#if P4_PRECISION_PTP
#include "p4_pps_loopback.h"
#endif
#include "p4_ota.h"

#define NS P4_PTP_NS
#define RX_DEPTH 16
#define HISTORY_POINTS 1440
#define WEEK_POINTS 168
#define WEEK_MINUTES (WEEK_POINTS * 60)
#define FAST_POINTS 60
#define HISTORY_PAGE 60
#define TS_FUTURE_NS 50000
#define PHY_ALLOWANCE_NS 10000
#define DELAY_BUDGET 32
#define MANAGEMENT_BUDGET 4
#define CFG_VERSION 1

typedef enum {DISABLED, LISTENING, PASSIVE, MASTER} role_t;
static const char *const state_names[] = {"INITIALIZING","ACQUIRING","GNSS_LOCKED","HOLDOVER","REACQUIRING","DEGRADED","FAULT"};
static const char *const role_names[] = {"DISABLED","LISTENING","PASSIVE","MASTER"};

typedef struct {
    uint64_t mac_ns;
    uint32_t length, link_generation, config_generation;
    uint8_t frame[P4_PTP_FRAME];
} packet_t;
typedef enum {
    STAMP_OK, STAMP_MAP, STAMP_FUTURE, STAMP_STALE, STAMP_MODEL, STAMP_BUDGET,
    STAMP_TX_WINDOW, STAMP_RESULT_COUNT,
} stamp_result_t;
typedef struct {
    unsigned sync, follow, announce, delay_req, delay_resp;
    unsigned hw_tx, hw_rx, missing, association, malformed, unsupported_rx, tx_errors, rate_drops;
    unsigned rx_drops, queue_peak, changes, failovers, timeouts, link_resets, foreign_drops;
    unsigned management_replies, management_ignored;
    unsigned rx_not_master, rx_rejected[STAMP_RESULT_COUNT], tx_rejected[STAMP_RESULT_COUNT];
    uint64_t tx_wait_max_ns, rx_processing_max_ns;
} stats_t;
typedef struct {
    uint32_t tick, phase_rms, cross_ns, uncertainty_ns;
    int32_t phase_ns, frequency_ppb;
    bool phase_valid, holdover;
} history_t;
typedef struct {
    uint32_t minute_capacity;
    bool in_psram;
    history_t hour[WEEK_POINTS];
    history_t minute[];
} long_history_t;
typedef struct {
    p4_ptp_reference_t ref;
    uint64_t bound, uncertainty, holdover_ns, last_election;
    uint64_t map_age_ns, map_bracket_ns, map_residual_ns;
    unsigned map_samples;
#if P4_PRECISION_PTP
    int64_t shadow_delta_ns;
    uint64_t next_anchor_update;
    bool shadow_valid;
#endif
    int64_t phase_min, phase_max;
    unsigned phase_rms, seconds_remaining, stack_bytes, free_heap;
    int32_t mac_frequency_ppb, anchor_applied_ns;
    int offset, flags;
    uint32_t domain;
    int32_t minor_version;
    int64_t utc_offset_expiry;
    bool offset_from_gnss;
    p4_ptp_state_t state;
    uint8_t accuracy;
    role_t role;
    bool map_valid, phase_statistics, history_extended, history_psram;
    uint8_t grandmaster[8], port[10];
    p4_ptp_peer_t peers[P4_PTP_PEERS];
    stats_t stats;
} public_t;

static struct {
    p4_ptp_config_t config;
    p4_ptp_leap_t leap;
    public_t published;
    QueueHandle_t queue;
    SemaphoreHandle_t lock, history_lock;
    TaskHandle_t worker;
    esp_eth_handle_t eth;
    uint8_t local[6], id[8];
    uint64_t (*now)(void);
    p4_ptp_reference_t (*reference)(void);
    uint32_t generation, network_gen, rx_drops, queue_peak, link_resets, reset;
    int32_t pps_comp;
    unsigned leap_indicator;
    bool enabled, receiving, link, supported;
    uint16_t revision;
    history_t fast[FAST_POINTS];
    long_history_t *history;
    uint32_t fast_tick, history_first, history_tick, week_tick;
} ptp;

static const char *const storage = "ptp";
typedef struct {uint32_t version; p4_ptp_config_t config;} saved_config_t;
typedef struct {uint32_t version; p4_ptp_leap_t leap;} saved_leap_t;
static void storage_read(void) {
    nvs_handle_t nvs;
    if (nvs_open(storage, NVS_READONLY, &nvs) != ESP_OK) return;
    saved_config_t saved = {0};
    size_t len = sizeof(saved);
    if (nvs_get_blob(nvs, "config_v2", &saved, &len) == ESP_OK && len == sizeof(saved) &&
        saved.version == CFG_VERSION && p4_ptp_config_valid(&saved.config)) {
        ptp.config = saved.config;
    } else {
        /* Leave the original blob available to the previous OTA image. */
        len = sizeof(saved);
        const size_t legacy_size = offsetof(saved_config_t, config) + offsetof(p4_ptp_config_t, minor_version);
        if (nvs_get_blob(nvs, "config", &saved, &len) == ESP_OK && len == legacy_size &&
            saved.version == CFG_VERSION) {
            saved.config.minor_version = 0;
            if (p4_ptp_config_valid(&saved.config)) ptp.config = saved.config;
        }
    }
    saved_leap_t leap = {0};
    len = sizeof(leap);
    if (nvs_get_blob(nvs, "utc", &leap, &len) == ESP_OK && len == sizeof(leap) && leap.version == CFG_VERSION &&
        leap.leap.offset >= 19 && leap.leap.offset <= 99 && leap.leap.observed_epoch >= P4_PTP_MIN_EPOCH &&
        leap.leap.valid_until >= leap.leap.observed_epoch - 2 && leap.leap.valid_until < P4_PTP_MAX_EPOCH)
        ptp.leap = leap.leap;
    nvs_close(nvs);
}
static esp_err_t storage_save(const char *key, const void *data, size_t size) {
    nvs_handle_t nvs;
    esp_err_t err = nvs_open(storage, NVS_READWRITE, &nvs);
    if (err != ESP_OK) return err;
    err = nvs_set_blob(nvs, key, data, size);
    if (err == ESP_OK) err = nvs_commit(nvs);
    nvs_close(nvs);
    return err;
}

bool p4_ptp_enabled(void) { return __atomic_load_n(&ptp.enabled, __ATOMIC_ACQUIRE); }
int32_t p4_ptp_pps_compensation(void) { return __atomic_load_n(&ptp.pps_comp, __ATOMIC_RELAXED); }
unsigned p4_ptp_ntp_leap(void) {
    return p4_ptp_enabled() ? __atomic_load_n(&ptp.leap_indicator, __ATOMIC_RELAXED) : 0;
}
void p4_ptp_link(bool up) {
    if (__atomic_exchange_n(&ptp.link, up, __ATOMIC_ACQ_REL) == up) return;
    __atomic_add_fetch(&ptp.network_gen, 1, __ATOMIC_RELEASE);
    if (!up) __atomic_add_fetch(&ptp.link_resets, 1, __ATOMIC_RELAXED);
    if (ptp.worker) xTaskNotifyGive(ptp.worker);
}
bool p4_ptp_observe_leap(const uint8_t *payload, size_t length, int64_t utc) {
    p4_ptp_leap_t verified;
    if (!p4_ptp_enabled() || !ptp.lock || !p4_ptp_timels(payload, length, utc, &verified)) return false;
    xSemaphoreTake(ptp.lock, portMAX_DELAY);
    bool crossing = ptp.leap.event_epoch && utc >= ptp.leap.event_epoch - 2;
    bool confirmed = crossing && utc >= ptp.leap.event_epoch &&
                     verified.offset == ptp.leap.offset + ptp.leap.change;
    if (confirmed && verified.event_epoch == ptp.leap.event_epoch) {
        verified.event_epoch = 0;
        verified.change = 0;
        verified.valid_until = utc + 30 * 86400LL;
    }
    if (!crossing || confirmed) ptp.leap = verified;
    xSemaphoreGive(ptp.lock);
    return confirmed;
}
#if SOC_EMAC_IEEE1588V2_SUPPORTED
static uint64_t emac_ns(const eth_mac_time_t *t) {
    if (!t || t->nanoseconds >= NS || (!t->seconds && !t->nanoseconds)) return 0;
    return (uint64_t)t->seconds * NS + t->nanoseconds;
}
#endif

bool p4_ptp_ingest(const uint8_t *frame, uint32_t length, const void *hw) {
    if (length < 14 || frame[12] != 0x88 || frame[13] != 0xf7 ||
        !__atomic_load_n(&ptp.receiving, __ATOMIC_ACQUIRE)) return false;
    packet_t p = {.length = length,
        .link_generation = __atomic_load_n(&ptp.network_gen, __ATOMIC_ACQUIRE),
        .config_generation = __atomic_load_n(&ptp.generation, __ATOMIC_ACQUIRE)};
#if SOC_EMAC_IEEE1588V2_SUPPORTED
    p.mac_ns = emac_ns(hw);
#else
    (void)hw;
#endif
    memcpy(p.frame, frame, length < sizeof(p.frame) ? length : sizeof(p.frame));
    if (xQueueSend(ptp.queue, &p, 0) != pdTRUE) {
        __atomic_add_fetch(&ptp.rx_drops, 1, __ATOMIC_RELAXED);
    } else {
        uint32_t depth = uxQueueMessagesWaiting(ptp.queue);
        if (depth > __atomic_load_n(&ptp.queue_peak, __ATOMIC_RELAXED))
            __atomic_store_n(&ptp.queue_peak, depth, __ATOMIC_RELAXED);
    }
    return true;
}

static bool active(uint32_t network_gen, uint32_t config_gen) {
    return p4_ptp_enabled() && __atomic_load_n(&ptp.link, __ATOMIC_ACQUIRE) &&
           network_gen == __atomic_load_n(&ptp.network_gen, __ATOMIC_ACQUIRE) &&
           config_gen == __atomic_load_n(&ptp.generation, __ATOMIC_ACQUIRE);
}

static uint64_t transmit(const void *message, size_t size, const uint8_t destination[6], bool timestamp, stats_t *s) {
    uint8_t frame[14 + P4_PTP_MANAGEMENT_REPLY_MAX] = {0};
    if (size > sizeof(frame) - 14) return 0;
    memcpy(frame, destination, 6);
    memcpy(frame + 6, ptp.local, 6);
    p4_ptp_put16(frame + 12, P4_PTP_ETHERTYPE);
    memcpy(frame + 14, message, size);
    uint32_t wire_size = (uint32_t)(14 + size);
    if (wire_size < 60) wire_size = 60;
#if SOC_EMAC_IEEE1588V2_SUPPORTED
    if (timestamp) {
        eth_mac_time_t t = {0};
        uint64_t started = ptp.now();
        esp_err_t err = esp_eth_transmit_ctrl_vargs(ptp.eth, &t, 2, frame, wire_size);
        uint64_t elapsed = ptp.now() - started;
        if (elapsed > s->tx_wait_max_ns) s->tx_wait_max_ns = elapsed;
        uint64_t value = err == ESP_OK ? emac_ns(&t) : 0;
        if (err != ESP_OK) ++s->tx_errors;
        else {
            ++s->sync;
            if (value) ++s->hw_tx;
            else ++s->missing;
        }
        return value;
    }
#else
    (void)timestamp;
#endif
    if (esp_eth_transmit(ptp.eth, frame, wire_size) == ESP_OK) return 1;
    ++s->tx_errors;
    return 0;
}

static stamp_result_t stamp_event(const p4_clock_map_t *map, const p4_ptp_timeline_t *timeline,
    uint64_t mac, const p4_ptp_reference_t *ref, int correction, int anchor_ns, int offset, unsigned max_error,
    uint64_t tx_start, p4_ptp_stamp_t *out, uint64_t *mapped) {
    uint64_t system, bound;
    uint64_t now = ref->view.now_ns;
    p4_map_result_t result = p4_clock_map_convert_event(map, mac, now, &system, &bound);
    if (result != P4_MAP_OK) return result == P4_MAP_FUTURE ? STAMP_FUTURE : STAMP_MAP;
    if (tx_start && system < tx_start && tx_start - system > bound + TS_FUTURE_NS)
        return STAMP_TX_WINDOW;
    if (now > system && now - system > P4_PTP_EVENT_MAX_AGE_NS) return STAMP_STALE;
    correction += anchor_ns;
    bound += (uint64_t)(anchor_ns < 0 ? -anchor_ns : anchor_ns);
    const p4_clock_view_t *view = p4_ptp_event_model(timeline, &ref->view, system, offset);
    if (!view || (correction < 0 && system < (uint64_t)-correction)) return STAMP_MODEL;
    /* The event predates the receive worker's fresh view. Retain the larger
     * of that live budget and the historical projection's own allowance. */
    double ppm = view->sample.uncertainty.frequency_uncertainty_ppm;
    if (!isfinite(ppm) || ppm < 0 || ppm > 1000000) return STAMP_BUDGET;
    uint64_t clock_bound = ntp_saturating_add(view->sample.uncertainty.total_ns,
        (uint64_t)ceil((double)(system - view->now_ns) * ppm / 1e6));
    if (clock_bound < ref->view.sample.uncertainty.total_ns)
        clock_bound = ref->view.sample.uncertainty.total_ns;
    if (ntp_saturating_add(clock_bound, bound + PHY_ALLOWANCE_NS +
                          (uint64_t)p4_hwntp_timestamp_resolution_ns()) > max_error)
        return STAMP_BUDGET;
    /* Select the model by the physical MAC event, before path compensation.
     * Apply a signed latency correction within that same model. */
    if (!p4_ptp_stamp(view, system + (int64_t)correction, offset, out)) return STAMP_MODEL;
    if (mapped) *mapped = system;
    return STAMP_OK;
}

static void sync_frame(public_t *p, const p4_ptp_config_t *cfg, const p4_ptp_leap_t *ls,
                       const p4_clock_map_t *map, const p4_ptp_timeline_t *timeline,
                       uint16_t seq, uint32_t net_gen, uint32_t cfg_gen) {
    if (!active(net_gen, cfg_gen)) return;
    struct ptp_sync_s sync = {0};
    p4_ptp_header(&sync.header, PTP_MSGTYPE_SYNC, sizeof(sync), cfg, ptp.id, seq);
    uint64_t before = ptp.now();
    uint64_t mac = transmit(&sync, sizeof(sync), p4_ptp_multicast, true, &p->stats);
    if (!mac) return;
    p4_ptp_reference_t ref = ptp.reference();
    struct ptp_follow_up_s follow = {0};
    p4_ptp_stamp_t stamp;
    /* IDF returns the timestamp for this descriptor synchronously. Also reject
     * a delivery outside this transaction or a clock/link change in flight. */
    stamp_result_t result = STAMP_MODEL;
    if (ref.view.generation == p->ref.view.generation &&
        ref.view.phase_generation == p->ref.view.phase_generation && !ref.calendar_conflict &&
        active(net_gen, cfg_gen) && p4_ptp_offset(cfg, ls, ref.view.sample.time.unix_sec) == p->offset)
        result = stamp_event(map, timeline, mac, &ref, cfg->tx_ns, p->anchor_applied_ns, p->offset, cfg->max_error_ns,
                             before, &stamp, NULL);
    if (result != STAMP_OK) {
        ++p->stats.association;
        ++p->stats.tx_rejected[result];
        return;
    }
    p4_ptp_header(&follow.header, PTP_MSGTYPE_FOLLOW_UP, sizeof(follow), cfg, ptp.id, seq);
    p4_ptp_encode_stamp(follow.origintimestamp, stamp);
    p->stats.follow += transmit(&follow, sizeof(follow), p4_ptp_multicast, false, &p->stats) != 0;
}

static void delay_frame(public_t *p, const p4_ptp_config_t *cfg, const p4_ptp_leap_t *ls,
                        const p4_clock_map_t *map, const p4_ptp_timeline_t *timeline,
                        const packet_t *packet, const struct ptp_header_s *request,
                        uint32_t net_gen, uint32_t cfg_gen) {
    if (!packet->mac_ns) { ++p->stats.missing; return; }
    ++p->stats.hw_rx;
    struct ptp_delay_resp_s reply = {0};
    p4_ptp_stamp_t stamp;
    uint64_t mapped;
    /* Read after dequeue so a packet enqueued during this pass cannot be
     * compared with a processing time from before its capture. */
    p4_ptp_reference_t ref = ptp.reference();
    stamp_result_t result = STAMP_MODEL;
    if (!ref.calendar_conflict && p4_ptp_offset(cfg, ls, ref.view.sample.time.unix_sec) == p->offset)
        result = stamp_event(map, timeline, packet->mac_ns, &ref, -cfg->rx_ns, p->anchor_applied_ns, p->offset,
                             cfg->max_error_ns, 0, &stamp, &mapped);
    if (result != STAMP_OK || !active(net_gen, cfg_gen)) {
        ++p->stats.association;
        ++p->stats.rx_rejected[result != STAMP_OK ? result : STAMP_MODEL];
        return;
    }
    if (ref.view.now_ns >= mapped && ref.view.now_ns - mapped > p->stats.rx_processing_max_ns)
        p->stats.rx_processing_max_ns = ref.view.now_ns - mapped;
    p4_ptp_header(&reply.header, PTP_MSGTYPE_DELAY_RESP, sizeof(reply), cfg, ptp.id,
                  p4_ptp_get16(request->sequenceid));
    memcpy(reply.header.correction, request->correction, 8);
    memcpy(reply.reqidentity, request->sourceidentity, 8);
    memcpy(reply.reqportindex, request->sourceportindex, 2);
    p4_ptp_encode_stamp(reply.receivetimestamp, stamp);
    p->stats.delay_resp += transmit(&reply, sizeof(reply), p4_ptp_multicast, false, &p->stats) != 0;
}

#if P4_PRECISION_PTP
static void compare_pps_anchor(public_t *p, const p4_clock_map_t *map, uint64_t now)
{
    p->shadow_valid = false;
    if (!p->map_valid || !p->ref.view.sample.locked || !p->ref.phase_valid ||
        !p->ref.last_pps_ns || now < p->ref.last_pps_ns) return;
    p4_pps_loopback_t loop = p4_pps_loopback_snapshot();
    if (!loop.phase_valid || !loop.steering || llabs(loop.phase_ns) > 5000) return;
    uint64_t gps_age = now - p->ref.last_pps_ns;
    if (gps_age > NS || llabs((int64_t)gps_age - loop.gps_capture_age_us * 1000LL) > 10000000)
        return;
    /* Hardware phase ties this MAC edge to the trusted GPS capture. The
     * existing map supplies the integer MAC second label only. Reject an
     * ambiguous label or an anchor outside the map's valid time window. */
    int64_t system_edge = (int64_t)p->ref.last_pps_ns + loop.phase_ns;
    double mac_delta = ((double)(system_edge - (int64_t)map->b.system_ns) -
                        map->intercept_ns) / map->rate;
    int64_t estimate = (int64_t)map->b.mac_ns + llround(mac_delta);
    if (estimate <= 0) return;
    uint64_t mac_edge = ((uint64_t)estimate + NS / 2) / NS * NS;
    if (llabs(estimate - (int64_t)mac_edge) > 100000) return;
    uint64_t mapped, bound;
    if (!p4_clock_map_convert(map, mac_edge, now, &mapped, &bound)) return;
    /* Keeping the same rate makes this phase shift the difference for
     * every packet converted with this snapshot. The bounded correction
     * is applied separately from map and timeline validity checks. */
    p->shadow_delta_ns = system_edge - (int64_t)mapped;
    p->shadow_valid = true;
}
#endif

static void clock_quality(public_t *p, const p4_ptp_config_t *c, const p4_ptp_leap_t *ls,
                          const p4_clock_map_t *map, uint64_t now, bool had_lock) {
    uint64_t value;
    p->map_valid = p4_clock_map_convert(map, map->b.mac_ns, now, &value, &p->bound);
    if (p->map_valid) {
        p->map_age_ns = now - map->b.system_ns;
        p->map_bracket_ns = 2 * (map->b.bound_ns - P4_MAC_BRACKET_ALLOWANCE_NS);
        p->map_residual_ns = (uint64_t)ceil(map->residual_ns);
        p->map_samples = map->count;
    }
#if P4_PRECISION_PTP
    compare_pps_anchor(p, map, now);
    if (now >= p->next_anchor_update) {
        p->anchor_applied_ns = p4_ptp_anchor_step(p->anchor_applied_ns, p->shadow_delta_ns,
            p->shadow_valid && !p->ref.calendar_conflict);
        p->next_anchor_update = now + NS / 4;
    }
#endif
    p->mac_frequency_ppb = p->map_valid ?
        (int32_t)llround((map->rate * p->ref.view.utc_rate - 1.0) * NS) : 0;
    int64_t utc = p->ref.view.sample.time.unix_sec;
    p->offset = p4_ptp_offset(c, ls, utc);
    p->offset_from_gnss = p->offset && p->offset == ls->offset &&
                        utc >= ls->observed_epoch - 2 && utc < ls->valid_until;
    p->utc_offset_expiry = p->offset_from_gnss ? ls->valid_until : c->utc_valid_until;
    uint64_t anchor_allowance = (uint64_t)llabs(p->anchor_applied_ns);
    p->uncertainty = p->map_valid ? ntp_saturating_add(
        ntp_saturating_add(p->bound, anchor_allowance + PHY_ALLOWANCE_NS + (uint64_t)p4_hwntp_timestamp_resolution_ns()), p->ref.view.sample.uncertainty.total_ns) : UINT64_MAX;
    p->holdover_ns = !p->ref.view.sample.locked && now >= p->ref.last_pps_ns && p->ref.last_pps_ns ?
        now - p->ref.last_pps_ns : 0;
    uint64_t elapsed = p->holdover_ns / NS;
    uint64_t remaining = elapsed < (uint64_t)c->holdover_s ? (uint64_t)c->holdover_s - elapsed : 0;
    double ppm = p->ref.view.sample.uncertainty.frequency_uncertainty_ppm;
    p->seconds_remaining = 0;
    if (p->uncertainty < (uint64_t)c->max_error_ns && ppm >= 0 && isfinite(ppm)) {
        double bound_s = ppm > 0 ? ((uint64_t)c->max_error_ns - p->uncertainty) / (1000 * ppm) : remaining;
        p->seconds_remaining = (uint32_t)fmin((double)remaining, bound_s);
    }
    p->flags = 0;
    uint64_t age = p->ref.last_pps_ns ? p->holdover_ns : UINT64_MAX;
    p->state = p4_ptp_select(p->ref.view.sample.time.valid, p->ref.view.sample.locked,
        p->ref.view.sample.time.quality == SNTP_QUALITY_RTC_SQW, had_lock, p->map_valid,
        p->ref.calendar_conflict, p->ref.view.sample.uncertainty.frequency_warming_up,
        p->offset, p->uncertainty, c->max_error_ns, age, c->holdover_s);
    p->accuracy = p4_ptp_accuracy(p->state, p->uncertainty);
    if (p->state == GNSS_LOCKED || p->state == HOLDOVER) {
        /* timeTraceable/frequencyTraceable are claimed only with live GNSS
         * and a validated UTC offset. */
        p->flags = 0x0c | (p->state == GNSS_LOCKED ? 0x30 : 0) |
                   p4_ptp_leap_flag(ls, p->ref.view.sample.time.unix_sec);
    }
}

static long_history_t *allocate_history(void) {
    long_history_t *history = heap_caps_calloc(1, sizeof(*history) + WEEK_MINUTES * sizeof(history_t),
                                             MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT);
    if (history) {
        history->in_psram = true;
        history->minute_capacity = WEEK_MINUTES;
    } else {
        history = heap_caps_calloc(1, sizeof(*history) + HISTORY_POINTS * sizeof(history_t),
                                   MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
        if (history) history->minute_capacity = HISTORY_POINTS;
    }
    return history;
}

static void record_history(history_t *dst, uint32_t tick, const public_t *p) {
    *dst = (history_t){.tick=tick, .phase_ns=(int32_t)p->ref.phase_ns, .phase_valid=p->ref.phase_valid,
        .phase_rms=p->phase_rms, .cross_ns=p->map_valid ? (uint32_t)p->bound : UINT32_MAX,
        .uncertainty_ns=p->uncertainty < UINT32_MAX ? (uint32_t)p->uncertainty : UINT32_MAX,
        .frequency_ppb=p->mac_frequency_ppb, .holdover=p->state == HOLDOVER};
}

static uint64_t next_period(uint64_t scheduled, uint64_t now, uint64_t interval) {
    if (!scheduled || scheduled + interval <= now) return now + interval;
    return scheduled + interval;
}

static void service(void *unused) {
    (void)unused;
    static p4_clock_map_t map;
    static p4_ptp_timeline_t timeline;
    static p4_ptp_election_t election;
    static public_t p;
    p4_ptp_leap_t stored;
    xSemaphoreTake(ptp.lock, portMAX_DELAY);
    stored = ptp.leap;
    xSemaphoreGive(ptp.lock);
    uint64_t next_map = 0, next_sync = 0, next_announce = 0, listen_until = 0;
    uint64_t delay_second = 0, last_pps = 0, last_phase_pps = 0, last_save_attempt = 0;
    uint32_t network_gen = UINT32_MAX, config_gen = UINT32_MAX, reset_seen = 0;
    uint16_t sync_seq = 0, announce_seq = 0;
    unsigned delay_count = 0, management_count = 0, phase_at = 0, phase_count = 0;
    uint64_t management_second = 0;
    int previous_flags = 0, previous_offset = 0;
    uint8_t previous_accuracy = 0xfe;
    int64_t phase_history[60] = {0};
    bool filter = false, filter_failed = false, had_lock = false, history_requested = false;
    for (;;) {
        p4_ptp_config_t c;
        p4_ptp_leap_t ls;
        uint32_t cfg;
        xSemaphoreTake(ptp.lock, portMAX_DELAY);
        c = ptp.config;
        ls = ptp.leap;
        cfg = __atomic_load_n(&ptp.generation, __ATOMIC_ACQUIRE);
        xSemaphoreGive(ptp.lock);
        if (c.enabled != history_requested) {
            long_history_t *allocated = c.enabled ? allocate_history() : NULL;
            xSemaphoreTake(ptp.history_lock, portMAX_DELAY);
            long_history_t *retired = ptp.history;
            ptp.history = allocated;
            ptp.history_first = ptp.history_tick = ptp.week_tick = ptp.fast_tick = 0;
            memset(ptp.fast, 0, sizeof(ptp.fast));
            xSemaphoreGive(ptp.history_lock);
            free(retired);
            history_requested = c.enabled;
            p.history_extended = allocated != NULL;
            p.history_psram = allocated && allocated->in_psram;
        }
        uint64_t now = ptp.now();
        uint32_t net = __atomic_load_n(&ptp.network_gen, __ATOMIC_ACQUIRE);
        bool run = c.enabled && ptp.supported && __atomic_load_n(&ptp.link, __ATOMIC_ACQUIRE);
        if (config_gen != cfg || network_gen != net) {
            if (!c.enabled) {had_lock = false; last_pps = 0; last_phase_pps = 0; phase_count = phase_at = 0;}
            __atomic_store_n(&ptp.receiving, false, __ATOMIC_RELEASE);
            if (filter) esp_eth_ioctl(ptp.eth, ETH_CMD_DEL_MAC_FILTER, (void *)p4_ptp_multicast);
            filter = false;
            filter_failed = false;
            xQueueReset(ptp.queue);
            timeline.count = 0;
            memset(&election.peers, 0, sizeof(election.peers));
            memset(&map, 0, sizeof(map));
            p.anchor_applied_ns = 0;
            config_gen = cfg;
            network_gen = net;
            next_sync = next_announce = next_map = 0;
            listen_until = now + p4_ptp_interval(c.log_announce) * c.announce_timeout;
            if (run) {
                filter = esp_eth_ioctl(ptp.eth, ETH_CMD_ADD_MAC_FILTER, (void *)p4_ptp_multicast) == ESP_OK;
                filter_failed = !filter;
                __atomic_store_n(&ptp.receiving, filter, __ATOMIC_RELEASE);
            }
        }
        uint32_t reset = __atomic_load_n(&ptp.reset, __ATOMIC_RELAXED);
        if (reset_seen != reset) {
            memset(&p.stats, 0, sizeof(p.stats));
            p.last_election = 0;
            election.timeouts = election.drops = 0;
            reset_seen = reset;
        }
        uint8_t winner[8] = {0}, winning_port[10] = {0};
        p.state = c.enabled && (!ptp.supported || filter_failed) ? FAULT : INITIALIZING;
        p.flags = 0;
        p.map_valid = false;
        p.accuracy = 0xfe;
        p.seconds_remaining = 0;
        p.holdover_ns = 0;
        p.uncertainty = UINT64_MAX;
        p.role = c.enabled ? LISTENING : DISABLED;
        p.domain = (uint32_t)c.domain;
        p.minor_version = c.minor_version;
        if (run && filter && active(net, cfg)) {
            if (now >= next_map) {
                p4_hwntp_cross_observe(&map);
                next_map = now + NS / 4;
            }
            p.ref = ptp.reference();
            now = p.ref.view.now_ns;
            if (p.ref.view.sample.locked && p.ref.last_pps_ns) last_pps = p.ref.last_pps_ns;
            else if (last_pps) p.ref.last_pps_ns = last_pps;
            clock_quality(&p, &c, &ls, &map, now, had_lock);
            had_lock |= p.state == GNSS_LOCKED;
            if (!p.ref.phase_valid) phase_at = phase_count = 0;
            if (p.ref.phase_valid && p.ref.last_pps_ns != last_phase_pps) {
                last_phase_pps = p.ref.last_pps_ns;
                phase_history[phase_at] = p.ref.phase_ns;
                phase_at = (phase_at + 1) % 60;
                if (phase_count < 60) ++phase_count;
                double square = 0;
                p.phase_min = p.phase_max = phase_history[0];
                for (unsigned i = 0; i < phase_count; ++i) {
                    int64_t v = phase_history[i];
                    if (v < p.phase_min) p.phase_min = v;
                    if (v > p.phase_max) p.phase_max = v;
                    square += (double)v * v;
                }
                p.phase_rms = (uint32_t)sqrt(square / phase_count);
            }
            p.phase_statistics = phase_count != 0;
            p4_ptp_dataset_t local = {.priority1=c.priority1,.priority2=c.priority2,
                .clock_class=248,.accuracy=p.accuracy,.variance=0xffff};
            memcpy(local.identity, ptp.id, 8);
            bool qualified = p.state == GNSS_LOCKED || p.state == HOLDOVER;
            const p4_ptp_peer_t *best = p4_ptp_elect(&election, qualified ? &local : NULL, now, c.announce_timeout);
            if (c.automatic && best) {
                p.role = PASSIVE;
                memcpy(winner, best->dataset.identity, 8);
                memcpy(winning_port, best->port, 10);
            } else if (qualified && now >= listen_until) {
                p.role = MASTER;
                memcpy(winner, ptp.id, 8);
                memcpy(winning_port, ptp.id, 8);
                winning_port[9] = 1;
            }
            if (p.role == MASTER) p4_ptp_publish_model(&timeline, &p.ref.view, p.offset);
            packet_t packet;
            for (unsigned i = 0; i < 4 && xQueueReceive(ptp.queue, &packet, 0) == pdTRUE; ++i) {
                if (!active(net, cfg)) break;
                if (packet.link_generation != net || packet.config_generation != cfg) continue;
                struct ptp_header_s header;
                if (packet.length >= 34 + 14 && packet.frame[18] != c.domain) continue;
                if (!p4_ptp_parse(packet.frame, packet.length, ptp.local, c.domain, &header)) {
                    ++p.stats.malformed;
                    continue;
                }
                if (header.messagetype == PTP_MSGTYPE_ANNOUNCE) {
                    struct ptp_announce_s announce;
                    memcpy(&announce, packet.frame + 14, sizeof(announce));
                    if (p4_ptp_foreign(&election, &announce, now, c.announce_timeout, ptp.id) && c.automatic) {
                        best = p4_ptp_elect(&election, qualified ? &local : NULL, now, c.announce_timeout);
                        if (best) {
                            p.role = PASSIVE;
                            memcpy(winner, best->dataset.identity, 8);
                            memcpy(winning_port, best->port, 10);
                        }
                    }
                } else if (header.messagetype == PTP_MSGTYPE_DELAY_REQ) {
                    ++p.stats.delay_req;
                    if (now / NS != delay_second) { delay_second = now / NS; delay_count = 0; }
                    if (p.role != MASTER) ++p.stats.rx_not_master;
                    else if (delay_count++ >= DELAY_BUDGET) ++p.stats.rate_drops;
                    else delay_frame(&p, &c, &ls, &map, &timeline, &packet, &header, net, cfg);
                } else if (header.messagetype == P4_PTP_MANAGEMENT) {
                    if (management_second != now / NS) {
                        management_second = now / NS;
                        management_count = 0;
                    }
                    if (management_count >= MANAGEMENT_BUDGET) {++p.stats.rate_drops; continue;}
                    uint8_t reply[P4_PTP_MANAGEMENT_REPLY_MAX];
                    p4_ptp_port_state_t state = p.role == MASTER ? P4_PTP_PORT_MASTER :
                        p.role == PASSIVE ? P4_PTP_PORT_PASSIVE : P4_PTP_PORT_LISTENING;
                    size_t n = p4_ptp_management_reply(packet.frame + 14,
                        p4_ptp_get16(header.messagelength), &c, &local, state, p.offset,
                        (uint8_t)p.flags, p.state == GNSS_LOCKED, reply);
                    if (!n) {++p.stats.management_ignored; continue;}
                    ++management_count;
                    if (active(net, cfg) && transmit(reply, n, packet.frame + 6, false, &p.stats))
                        ++p.stats.management_replies;
                } else if (header.messagetype >= 12) ++p.stats.unsupported_rx;
            }
            bool changed = memcmp(winner, p.grandmaster, 8) || memcmp(winning_port, p.port, 10);
            if (changed) next_announce = next_sync = 0;
            bool quality_changed = p.flags != previous_flags || p.offset != previous_offset ||
                                   p.accuracy != previous_accuracy;
            previous_flags = p.flags;
            previous_offset = p.offset;
            previous_accuracy = p.accuracy;
            if (p.role == MASTER && active(net, cfg)) {
                if (now >= next_announce || quality_changed) {
                    struct ptp_announce_s announce;
                    p4_ptp_announce(&announce, &c, &local, ++announce_seq, p.offset, p.flags, p.state == GNSS_LOCKED);
                    p.stats.announce += transmit(&announce, sizeof(announce), p4_ptp_multicast, false, &p.stats) != 0;
                    next_announce = next_period(next_announce, now, p4_ptp_interval(c.log_announce));
                }
                if (now >= next_sync) {
                    sync_frame(&p, &c, &ls, &map, &timeline, ++sync_seq, net, cfg);
                    next_sync = next_period(next_sync, now, p4_ptp_interval(c.log_sync));
                }
            }
        }
        if (p.role != MASTER) timeline.count = 0;
        if (c.enabled && p.ref.view.sample.time.valid) {
            int64_t utc = p.ref.view.sample.time.unix_sec;
            unsigned leap = ls.event_epoch && utc >= ls.event_epoch - 2 ? 3 :
                            (unsigned)p4_ptp_leap_flag(&ls, utc);
            __atomic_store_n(&ptp.leap_indicator, leap, __ATOMIC_RELAXED);
        }
        if (ls.offset && (ls.offset != stored.offset || ls.event_epoch != stored.event_epoch ||
            ls.change != stored.change || ls.observed_epoch - stored.observed_epoch >= 7 * 86400) &&
            (!last_save_attempt || now - last_save_attempt > 60 * NS)) {
            saved_leap_t save = {.version=CFG_VERSION,.leap=ls};
            last_save_attempt = now;
            if (storage_save("utc", &save, sizeof(save)) == ESP_OK) stored = ls;
        }
        if (memcmp(winner, p.grandmaster, 8) || memcmp(winning_port, p.port, 10)) {
            ++p.stats.changes;
            p.last_election = now;
            if (p.role == MASTER && memcmp(p.grandmaster, (uint8_t[8]){0}, 8) &&
                memcmp(p.grandmaster, ptp.id, 8)) ++p.stats.failovers;
        }
        memcpy(p.grandmaster, winner, 8);
        memcpy(p.port, winning_port, 10);
        memcpy(p.peers, election.peers, sizeof(p.peers));
        p.stats.timeouts = election.timeouts;
        p.stats.foreign_drops = election.drops;
        p.stats.rx_drops = __atomic_load_n(&ptp.rx_drops, __ATOMIC_RELAXED);
        p.stats.queue_peak = __atomic_load_n(&ptp.queue_peak, __ATOMIC_RELAXED);
        p.stats.link_resets = __atomic_load_n(&ptp.link_resets, __ATOMIC_RELAXED);
        uint32_t second = (uint32_t)(now / NS);
        if (p4_ptp_enabled() && second != ptp.fast_tick &&
            xSemaphoreTake(ptp.history_lock, 0) == pdTRUE) {
            ptp.fast_tick = second;
            record_history(&ptp.fast[second % FAST_POINTS], second, &p);
            uint32_t minute = second / 60;
            if (ptp.history && minute && ptp.history_tick != minute) {
                if (!ptp.history_first) ptp.history_first = minute;
                ptp.history_tick = minute;
                record_history(&ptp.history->minute[minute % ptp.history->minute_capacity], minute, &p);
                uint32_t hour = minute / 60;
                if (!ptp.history->in_psram && hour && ptp.week_tick != hour) {
                    ptp.week_tick = hour;
                    record_history(&ptp.history->hour[hour % WEEK_POINTS], hour, &p);
                }
            }
            xSemaphoreGive(ptp.history_lock);
            p.stack_bytes = uxTaskGetStackHighWaterMark(NULL);
            p.free_heap = heap_caps_get_free_size(MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
        }
        xSemaphoreTake(ptp.lock, portMAX_DELAY);
        ptp.published = p;
        xSemaphoreGive(ptp.lock);
        /* Rate-bound RX wakeups even with a permanently full queue. */
        if (run && filter) vTaskDelay(pdMS_TO_TICKS(20) ? pdMS_TO_TICKS(20) : 1);
        else ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
    }
}

static void apply_config(const p4_ptp_config_t *c) {
    ptp.config = *c;
    __atomic_store_n(&ptp.enabled, c->enabled != 0, __ATOMIC_RELEASE);
    if (!c->enabled) __atomic_store_n(&ptp.leap_indicator, 0, __ATOMIC_RELAXED);
    __atomic_store_n(&ptp.pps_comp, c->enabled ? c->antenna_ns + c->input_ns : 0, __ATOMIC_RELEASE);
    __atomic_add_fetch(&ptp.generation, 1, __ATOMIC_RELEASE);
    if (ptp.worker) xTaskNotifyGive(ptp.worker);
}

void p4_ptp_init(esp_eth_handle_t eth, bool supported,
                 uint64_t (*now)(void), p4_ptp_reference_t (*reference)(void)) {
    ptp.eth = eth;
    ptp.now = now;
    ptp.reference = reference;
    ptp.config = p4_ptp_defaults();
    ptp.published.uncertainty = UINT64_MAX;
    esp_chip_info_t chip;
    esp_chip_info(&chip);
    ptp.revision = chip.revision;
    ptp.lock = xSemaphoreCreateMutex();
    ptp.history_lock = xSemaphoreCreateMutex();
    if (!ptp.lock || !ptp.history_lock) return;
    storage_read();
    ptp.published.minor_version = ptp.config.minor_version;
    ptp.supported = supported && esp_eth_ioctl(eth, ETH_CMD_G_MAC_ADDR, ptp.local) == ESP_OK;
    if (!ptp.supported) return;
    p4_ptp_identity(ptp.local, ptp.id);
    ptp.queue = xQueueCreate(RX_DEPTH, sizeof(packet_t));
    if (!ptp.queue || xTaskCreate(service, "ptp-grandmaster", 6144, NULL, 7, &ptp.worker) != pdPASS) {
        if (ptp.queue) vQueueDelete(ptp.queue);
        ptp.queue = NULL;
        ptp.supported = false;
        return;
    }
    xSemaphoreTake(ptp.lock, portMAX_DELAY);
    apply_config(&ptp.config);
    xSemaphoreGive(ptp.lock);
}

#define CONFIG_FIELDS(X) \
    X(enabled) X(automatic) X(domain) X(priority1) X(priority2) X(log_sync) X(log_announce) \
    X(announce_timeout) X(log_delay) X(antenna_ns) X(input_ns) X(tx_ns) X(rx_ns) \
    X(holdover_s) X(max_error_ns) X(utc_offset) X(minor_version)

static esp_err_t json_response(httpd_req_t *req, const char *json) {
    httpd_resp_set_type(req, "application/json");
    httpd_resp_set_hdr(req, "Cache-Control", "no-store");
    return httpd_resp_sendstr(req, json);
}
static esp_err_t bad(httpd_req_t *req, const char *status, const char *why) {
    httpd_resp_set_status(req, status);
    json_response(req, why);
    return ESP_FAIL; /* Close on rejected or unread request body. */
}
static esp_err_t send_config(httpd_req_t *req, const p4_ptp_config_t *c) {
    char json[512];
#define FIELD_FORMAT(key) "\"" #key "\":%" PRId32 ","
#define FIELD_VALUE(key) c->key,
    snprintf(json, sizeof(json), "{" CONFIG_FIELDS(FIELD_FORMAT) "\"utc_valid_until\":%" PRIu32 ",\"pps_output_supported\":false}",
             CONFIG_FIELDS(FIELD_VALUE) c->utc_valid_until);
#undef FIELD_FORMAT
#undef FIELD_VALUE
    return json_response(req, json);
}
static bool parse_config(char *body, p4_ptp_config_t *c) {
    struct field {const char *name; void *target;};
#define FIELD_ENTRY(k) {#k, &c->k},
    const struct field fields[] = {CONFIG_FIELDS(FIELD_ENTRY) FIELD_ENTRY(utc_valid_until)};
#undef FIELD_ENTRY
    uint32_t seen = 0;
    char *state = NULL;
    for (char *part = strtok_r(body, "&", &state); part; part = strtok_r(NULL, "&", &state)) {
        char *value = strchr(part, '=');
        if (!value) return false;
        *value++ = 0;
        size_t i = 0;
        while (i < sizeof(fields) / sizeof(fields[0]) && strcmp(part, fields[i].name)) ++i;
        if (i == sizeof(fields) / sizeof(fields[0]) || (seen & (1u << i))) return false;
        if (!*value || (*value != '-' && (*value < '0' || *value > '9'))) return false;
        char *end;
        errno = 0;
        long long n = strtoll(value, &end, 10);
        if (errno || end == value || *end) return false;
        if (fields[i].target == &c->utc_valid_until) {
            if (n < 0 || n > UINT32_MAX) return false;
            c->utc_valid_until = (uint32_t)n;
        } else {
            if (n < INT32_MIN || n > INT32_MAX) return false;
            *(int32_t *)fields[i].target = (int32_t)n;
        }
        seen |= 1u << i;
    }
    return seen && p4_ptp_config_valid(c);
}
static esp_err_t config_get(httpd_req_t *req) {
    if (!ptp.lock) return bad(req,"503 Service Unavailable","{\"error\":\"PTP unavailable\"}");
    xSemaphoreTake(ptp.lock, portMAX_DELAY);
    p4_ptp_config_t cfg = ptp.config;
    xSemaphoreGive(ptp.lock);
    return send_config(req, &cfg);
}
static esp_err_t config_put(httpd_req_t *req) {
    if (!p4_ota_authenticated(req)) return bad(req,"401 Unauthorized","{\"error\":\"Invalid update key\"}");
    if (!ptp.lock) return bad(req,"503 Service Unavailable","{\"error\":\"PTP unavailable\"}");
    char body[600], type[48];
    if (httpd_req_get_hdr_value_str(req,"Content-Type",type,sizeof(type)) != ESP_OK ||
        strcmp(type,"application/x-www-form-urlencoded"))
        return bad(req,"415 Unsupported Media Type","{\"error\":\"Expected form-urlencoded data\"}");
    if (!req->content_len || req->content_len >= sizeof(body))
        return bad(req,"400 Bad Request","{\"error\":\"Invalid configuration size\"}");
    size_t done = 0;
    while (done < req->content_len) {
        int n = httpd_req_recv(req, body + done, req->content_len - done);
        if (n <= 0) return ESP_FAIL;
        done += (size_t)n;
    }
    if (memchr(body, 0, done)) return bad(req,"400 Bad Request","{\"error\":\"Invalid configuration data\"}");
    body[done] = 0;
    xSemaphoreTake(ptp.lock, portMAX_DELAY);
    p4_ptp_config_t cfg = ptp.config;
    bool valid = parse_config(body, &cfg);
    bool changed = memcmp(&cfg, &ptp.config, sizeof(cfg)) != 0;
    xSemaphoreGive(ptp.lock);
    if (!valid) return bad(req,"400 Bad Request","{\"error\":\"Invalid PTP configuration\"}");
    if (cfg.enabled && !ptp.supported)
        return bad(req,"409 Conflict","{\"error\":\"Hardware timestamping unavailable\"}");
    if (changed) {
        saved_config_t saved = {.version=CFG_VERSION,.config=cfg};
        esp_err_t err = storage_save("config_v2", &saved, sizeof(saved));
        if (err != ESP_OK) return bad(req,"500 Internal Server Error","{\"error\":\"Configuration could not be saved\"}");
        xSemaphoreTake(ptp.lock, portMAX_DELAY);
        apply_config(&cfg);
        xSemaphoreGive(ptp.lock);
    }
    return send_config(req, &cfg);
}

static void identity_text(const uint8_t *id, size_t n, char *out) {
    static const char digits[] = "0123456789abcdef";
    for (size_t i = 0; i < n; ++i) {
        out[2*i] = digits[id[i] >> 4];
        out[2*i+1] = digits[id[i] & 15];
    }
    out[2*n] = 0;
}
static const char *boolean(bool b) { return b ? "true" : "false"; }
static const char *num(char out[24], int64_t n, bool valid) {
    if (!valid) return "null";
    snprintf(out, 24, "%" PRId64, n);
    return out;
}
static public_t snapshot(void) {
    public_t p = {.uncertainty=UINT64_MAX,.state=FAULT};
    if (ptp.lock) {
        xSemaphoreTake(ptp.lock, portMAX_DELAY);
        p = ptp.published;
        xSemaphoreGive(ptp.lock);
    }
    return p;
}
static esp_err_t status_get(httpd_req_t *req) {
    public_t p = snapshot();
    char gm[17], local[17], cross[24], error[24], offset[24], accuracy[24], expiry[24], resolution[24];
    identity_text(p.grandmaster, 8, gm);
    identity_text(ptp.id, 8, local);
    char json[2200], mapping[4][24];
#if P4_PRECISION_PTP
    p4_pps_loopback_t loop = p4_pps_loopback_snapshot();
    bool steered = loop.adjustments != 0;
#else
    bool steered = false;
#endif
    bool advertised = p.role == MASTER;
    uint32_t increment = p4_hwntp_timestamp_resolution_ns();
    snprintf(json, sizeof(json),
        "{\"enabled\":%s,\"hardware_timestamping\":%s,\"ethernet_link\":%s,\"state\":\"%s\","
        "\"role\":\"%s\",\"local_clock_identity\":\"%s\",\"port_number\":1,\"grandmaster_identity\":%s%s%s,"
        "\"ptp_version\":2,\"ptp_minor_version\":%" PRId32 ",\"domain\":%" PRIu32 ",\"transport\":\"L2\",\"delay_mechanism\":\"E2E\",\"two_step\":true,\"silicon_revision\":%u,"
        "\"pps_output_supported\":false,\"external_emac_capture_supported\":false,\"hardware_clock_steered\":%s,"
        "\"extended_history_available\":%s,\"extended_history_memory\":\"%s\",\"week_history_resolution_seconds\":%s,"
        "\"hardware_timestamp_resolution_ns\":%s,\"management_get_supported\":true,"
        "\"clock_class\":%s,\"clock_accuracy\":%s,\"offset_scaled_log_variance\":%s,\"steps_removed\":%s,"
        "\"ptp_timescale\":true,\"current_utc_offset\":%s,\"current_utc_offset_valid\":%s,"
        "\"utc_offset_source\":%s,\"utc_offset_expires_utc\":%s,"
        "\"time_traceable\":%s,\"frequency_traceable\":%s,\"leap59\":%s,\"leap61\":%s,\"time_source\":%s,"
        "\"uncertainty_ns\":%s,\"cross_timestamp_uncertainty_ns\":%s,"
        "\"cross_timestamp_bracket_ns\":%s,\"cross_timestamp_fit_residual_ns\":%s,"
        "\"cross_timestamp_model_age_ns\":%s,\"cross_timestamp_fit_samples\":%s,\"holdover_seconds\":%" PRIu64 ",\"remaining_holdover_seconds\":%u}",
        boolean(p4_ptp_enabled()), boolean(ptp.supported), boolean(__atomic_load_n(&ptp.link,__ATOMIC_ACQUIRE)),
        state_names[p.state], role_names[p.role], local, strcmp(gm,"0000000000000000") ? "\"" : "",
        strcmp(gm,"0000000000000000") ? gm : "null", strcmp(gm,"0000000000000000") ? "\"" : "",
        p.minor_version, p.domain, ptp.revision, boolean(steered), boolean(p.history_extended), p.history_psram ? "PSRAM" : p.history_extended ? "internal" : "none",
        p.history_psram ? "60" : p.history_extended ? "3600" : "null", num(resolution,increment,increment != 0), advertised ? "248" : "null", num(accuracy,p.accuracy,advertised), advertised ? "65535" : "null",
        advertised ? "0" : "null", num(offset,p.offset,p.offset && p.map_valid),
        boolean(p.offset && p.map_valid), p.offset && p.map_valid ?
            (p.offset_from_gnss ? "\"GNSS\"" : "\"MANUAL\"") : "null",
        num(expiry,p.utc_offset_expiry,p.offset && p.map_valid), boolean(advertised && (p.flags & 16)),
        boolean(advertised && (p.flags & 32)), boolean(advertised && (p.flags & 2)), boolean(advertised && (p.flags & 1)),
        advertised ? (p.state == GNSS_LOCKED ? "32" : "160") : "null",
        num(error,(int64_t)p.uncertainty,p.uncertainty != UINT64_MAX), num(cross,p.bound,p.map_valid),
        num(mapping[0],p.map_bracket_ns,p.map_valid), num(mapping[1],p.map_residual_ns,p.map_valid),
        num(mapping[2],p.map_age_ns,p.map_valid), num(mapping[3],p.map_samples,p.map_valid),
        p.holdover_ns / NS, p.seconds_remaining);
#if P4_PRECISION_PTP
    size_t length = strlen(json);
    if (length && json[length - 1] == '}') {
        char phase[24];
        snprintf(json + length - 1, sizeof(json) - length + 1,
            ",\"pps_loopback_active\":%s,\"pps_loopback_capture_hz\":%" PRIu32
            ",\"pps_loopback_gps_edges\":%" PRIu32 ",\"pps_loopback_emac_edges\":%" PRIu32
            ",\"pps_loopback_phase_ns\":%s,\"emac_steering_active\":%s"
            ",\"emac_startup_phase_aligned\":%s,\"emac_frequency_adjustments\":%" PRIu32
            ",\"emac_adjustment_errors\":%" PRIu32 "}",
            boolean(loop.active), loop.resolution_hz, loop.gps_edges, loop.emac_edges,
            num(phase, loop.phase_ns, loop.phase_valid),
            boolean(loop.steering), boolean(loop.startup_aligned), loop.adjustments, loop.adjustment_errors);
    }
#endif
#if P4_PRECISION_PTP
    size_t end = strlen(json);
    if (end && json[end - 1] == '}') {
        char delta[24];
        snprintf(json + end - 1, sizeof(json) - end + 1,
            ",\"pps_anchor_shadow_delta_ns\":%s,\"pps_anchor_applied_ns\":%" PRId32 "}",
            num(delta, p.shadow_delta_ns, p.map_valid && p.shadow_valid), p.anchor_applied_ns);
    }
#endif
    return json_response(req, json);
}

static esp_err_t clock_get(httpd_req_t *req) {
    public_t p = snapshot();
    char json[1250], value[15][24];
#if P4_PRECISION_PTP
    int32_t applied_ppb = p4_pps_loopback_snapshot().applied_ppb;
#else
    int32_t applied_ppb = 0;
#endif
    p4_ptp_stamp_t tai = {0};
    p4_clock_view_t *v = &p.ref.view;
    bool valid = p4_ptp_enabled() && v->sample.time.valid && p.role != DISABLED &&
                 __atomic_load_n(&ptp.receiving, __ATOMIC_ACQUIRE);
    bool tai_valid = valid && p4_ptp_stamp(v, v->now_ns, p.offset, &tai);
    snprintf(json,sizeof(json),
        "{\"utc_seconds\":%s,\"utc_nanoseconds\":%s,\"tai_seconds\":%s,\"tai_nanoseconds\":%s,"
        "\"monotonic_ns\":%s,\"last_pps_ns\":%s,\"last_gnss_monotonic_ns\":%s,\"last_gnss_utc_seconds\":%s,"
        "\"gnss_phase_ns\":%s,\"filtered_phase_ns\":%s,\"phase_rms_ns\":%s,\"phase_peak_to_peak_ns\":%s,"
        "\"oscillator_frequency_error_ppb\":%s,\"emac_correlation_ppb\":%s,\"applied_emac_frequency_ppb\":%" PRId32 ","
        "\"rejected_pps\":%" PRIu64 ",\"worker_stack_free_bytes\":%u,\"heap_free_bytes\":%u}",
        num(value[0],v->sample.time.unix_sec,valid),num(value[1],tai_valid ? tai.nanoseconds :
            (int64_t)((uint64_t)v->sample.time.fraction * NS >> 32),valid),
        num(value[2],tai.seconds,tai_valid),num(value[3],tai.nanoseconds,tai_valid),
        num(value[4],v->now_ns,valid),num(value[5],p.ref.last_pps_ns,valid && p.ref.last_pps_ns),
        num(value[6],p.ref.last_gnss_ns,valid && p.ref.last_gnss_ns),num(value[7],p.ref.gnss_epoch,valid && p.ref.last_gnss_ns),
        num(value[8],p.ref.phase_ns,valid && p.ref.phase_valid),num(value[9],p.ref.filtered_ns,valid && p.ref.phase_valid),
        num(value[10],p.phase_rms,valid && p.phase_statistics),num(value[11],p.phase_max-p.phase_min,valid && p.phase_statistics),
        num(value[12],p.ref.raw_ppb,valid && v->sample.locked),num(value[13],p.mac_frequency_ppb,p.map_valid),
        applied_ppb,p.ref.rejected,p.stack_bytes,p.free_heap);
    return json_response(req,json);
}

static esp_err_t stats_get(httpd_req_t *req) {
    public_t p = snapshot();
    stats_t *s = &p.stats;
    char json[1600], latency[3][24];
    snprintf(json,sizeof(json),
        "{\"sync_tx\":%u,\"follow_up_tx\":%u,\"announce_tx\":%u,\"delay_req_rx\":%u,\"delay_resp_tx\":%u,"
        "\"hardware_tx\":%u,\"hardware_rx\":%u,\"missing_timestamps\":%u,\"timestamp_association_failures\":%u,"
        "\"timestamp_errors\":%u,\"malformed_packets\":%u,\"unsupported_rx\":%u,\"tx_errors\":%u,\"rate_limited\":%u,"
        "\"delay_req_not_master\":%u,\"rx_map_rejected\":%u,\"rx_future_rejected\":%u,\"rx_stale_rejected\":%u,"
        "\"rx_model_rejected\":%u,\"rx_budget_rejected\":%u,\"tx_map_rejected\":%u,\"tx_future_rejected\":%u,"
        "\"tx_stale_rejected\":%u,\"tx_model_rejected\":%u,\"tx_budget_rejected\":%u,\"tx_window_rejected\":%u,"
        "\"queue_drops\":%u,\"queue_depth\":%u,\"queue_peak\":%u,\"queue_capacity\":%u,\"grandmaster_changes\":%u,"
        "\"announce_timeouts\":%u,\"foreign_table_drops\":%u,\"link_resets\":%u,\"failovers\":%u,\"last_election_monotonic_ns\":%s,"
        "\"management_replies\":%u,\"management_ignored\":%u,\"tx_wait_max_ns\":%s,\"rx_processing_max_ns\":%s}",
        s->sync,s->follow,s->announce,s->delay_req,s->delay_resp,s->hw_tx,s->hw_rx,s->missing,s->association,
        s->missing+s->association,s->malformed,s->unsupported_rx,s->tx_errors,s->rate_drops,
        s->rx_not_master,s->rx_rejected[STAMP_MAP],s->rx_rejected[STAMP_FUTURE],s->rx_rejected[STAMP_STALE],
        s->rx_rejected[STAMP_MODEL],s->rx_rejected[STAMP_BUDGET],s->tx_rejected[STAMP_MAP],s->tx_rejected[STAMP_FUTURE],
        s->tx_rejected[STAMP_STALE],s->tx_rejected[STAMP_MODEL],s->tx_rejected[STAMP_BUDGET],s->tx_rejected[STAMP_TX_WINDOW],
        s->rx_drops,
        ptp.queue ? (unsigned)uxQueueMessagesWaiting(ptp.queue) : 0,s->queue_peak,RX_DEPTH,s->changes,s->timeouts,
        s->foreign_drops,s->link_resets,s->failovers,num(latency[0],p.last_election,p.last_election != 0),
        s->management_replies,s->management_ignored,num(latency[1],s->tx_wait_max_ns,s->tx_wait_max_ns != 0),
        num(latency[2],s->rx_processing_max_ns,s->rx_processing_max_ns != 0));
    return json_response(req,json);
}

static esp_err_t peers_get(httpd_req_t *req) {
    public_t p = snapshot();
    httpd_resp_set_type(req,"application/json");
    if (httpd_resp_sendstr_chunk(req,"[") != ESP_OK) return ESP_FAIL;
    bool comma = false;
    for (size_t i = 0; i < P4_PTP_PEERS; ++i) {
        const p4_ptp_peer_t *peer = &p.peers[i];
        if (!peer->count) continue;
        char json[300], id[17], port[21];
        identity_text(peer->dataset.identity,8,id);
        identity_text(peer->port,10,port);
        snprintf(json,sizeof(json),"%s{\"grandmaster_identity\":\"%s\",\"port_identity\":\"%s\","
            "\"qualified\":%s,\"clock_class\":%u,\"priority1\":%u,\"priority2\":%u,\"steps_removed\":%u,\"last_seen_ns\":%" PRIu64 "}",
            comma ? "," : "",id,port,boolean(peer->count >= 2),peer->dataset.clock_class,peer->dataset.priority1,
            peer->dataset.priority2,peer->dataset.steps,peer->last_ns);
        if (httpd_resp_sendstr_chunk(req,json) != ESP_OK) return ESP_FAIL;
        comma = true;
    }
    if (httpd_resp_sendstr_chunk(req,"]") != ESP_OK) return ESP_FAIL;
    return httpd_resp_sendstr_chunk(req,NULL);
}
static esp_err_t history_get(httpd_req_t *req) {
    char query[64], requested[12], *tail;
    uint32_t minutes = 60, before = UINT32_MAX;
    if (httpd_req_get_url_query_len(req)) {
        if (httpd_req_get_url_query_str(req,query,sizeof(query)) != ESP_OK)
            return bad(req,"400 Bad Request","{\"error\":\"Invalid history query\"}");
        if (httpd_query_key_value(query,"minutes",requested,sizeof(requested)) == ESP_OK) {
            unsigned long m = strtoul(requested,&tail,10);
            if (*tail || (m != 1 && m != 15 && m != 60 && m != 1440 && m != WEEK_MINUTES))
                return bad(req,"400 Bad Request","{\"error\":\"Use minutes=1,15,60,1440,10080\"}");
            minutes = (uint32_t)m;
        }
        if (httpd_query_key_value(query,"before",requested,sizeof(requested)) == ESP_OK) {
            errno = 0;
            unsigned long end = strtoul(requested,&tail,10);
            if (requested[0] < '0' || requested[0] > '9' || *tail || errno || end == 0 || end >= UINT32_MAX)
                return bad(req,"400 Bad Request","{\"error\":\"Invalid history cursor\"}");
            before = (uint32_t)end;
        }
    }
    history_t page[HISTORY_PAGE];
    size_t count = 0;
    uint32_t step_seconds = minutes == 1 ? 1 : 60;
    if (ptp.history_lock) {
        xSemaphoreTake(ptp.history_lock,portMAX_DELAY);
        const history_t *ring = NULL;
        uint32_t latest = 0, capacity = 0, first_record = 1;
        if (step_seconds == 1) {ring = ptp.fast; latest = ptp.fast_tick; capacity = FAST_POINTS;}
        else if (ptp.history && minutes == WEEK_MINUTES && !ptp.history->in_psram) {
            step_seconds = 3600;
            ring = ptp.history->hour; latest = ptp.week_tick; capacity = WEEK_POINTS;
        } else if (ptp.history) {
            ring = ptp.history->minute; latest = ptp.history_tick; capacity = ptp.history->minute_capacity;
            first_record = ptp.history_first;
        }
        uint32_t range = minutes * 60 / step_seconds;
        uint32_t end = (before-1) / step_seconds;
        if (end > latest) end = latest;
        uint32_t first = end >= range ? end - range + 1 : 1;
        uint32_t oldest = latest >= capacity && capacity ? latest - capacity + 1 : 1;
        if (first < oldest) first = oldest;
        if (first < first_record) first = first_record;
        if (ring && first <= end) {
            uint32_t step = (end-first+HISTORY_PAGE) / HISTORY_PAGE;
            /* Anchor downsampling at the newest sample in the requested window. */
            first += (end-first) % step;
            for (uint32_t t = first; t <= end && count < HISTORY_PAGE; t += step) {
                history_t point = ring[t % capacity];
                if (point.tick == t) page[count++] = point;
            }
        }
        xSemaphoreGive(ptp.history_lock);
    }
    httpd_resp_set_type(req,"application/json");
    if (httpd_resp_sendstr_chunk(req,"[") != ESP_OK) return ESP_FAIL;
    for (size_t i = 0; i < count; ++i) {
        history_t *p = &page[i];
        char json[280], v[5][24];
        snprintf(json,sizeof(json),"%s{\"uptime_seconds\":%u,\"phase_ns\":%s,\"phase_rms_ns\":%s,"
            "\"emac_correlation_ppb\":%s,\"cross_timestamp_uncertainty_ns\":%s,\"holdover_uncertainty_ns\":%s}",
            i ? "," : "",(unsigned)(p->tick*step_seconds),num(v[0],p->phase_ns,p->phase_valid),num(v[1],p->phase_rms,p->phase_valid),
            num(v[2],p->frequency_ppb,p->cross_ns != UINT32_MAX),num(v[3],p->cross_ns,p->cross_ns != UINT32_MAX),
            num(v[4],p->uncertainty_ns,p->holdover && p->uncertainty_ns != UINT32_MAX));
        if (httpd_resp_sendstr_chunk(req,json) != ESP_OK) return ESP_FAIL;
    }
    if (httpd_resp_sendstr_chunk(req,"]") != ESP_OK) return ESP_FAIL;
    return httpd_resp_sendstr_chunk(req,NULL);
}
static esp_err_t stats_reset(httpd_req_t *req) {
    if (!p4_ota_authenticated(req)) return bad(req,"401 Unauthorized","{\"error\":\"Invalid update key\"}");
    if (req->content_len) return bad(req,"400 Bad Request","{\"error\":\"Use an empty body\"}");
    __atomic_store_n(&ptp.rx_drops,0,__ATOMIC_RELAXED);
    __atomic_store_n(&ptp.queue_peak,0,__ATOMIC_RELAXED);
    __atomic_store_n(&ptp.link_resets,0,__ATOMIC_RELAXED);
    __atomic_add_fetch(&ptp.reset,1,__ATOMIC_RELAXED);
    if (ptp.worker) xTaskNotifyGive(ptp.worker);
    return json_response(req,"{\"ok\":true}");
}

extern const char ptp_html_start[] asm("_binary_ptp_html_start");
static esp_err_t page_get(httpd_req_t *req) {
    httpd_resp_set_type(req,"text/html; charset=utf-8");
    httpd_resp_set_hdr(req,"Cache-Control","no-store");
    return httpd_resp_sendstr(req,ptp_html_start);
}
esp_err_t p4_ptp_register(httpd_handle_t server) {
    const httpd_uri_t routes[] = {
        {.uri="/ptp",.method=HTTP_GET,.handler=page_get},
        {.uri="/api/ptp/status",.method=HTTP_GET,.handler=status_get},
        {.uri="/api/ptp/config",.method=HTTP_GET,.handler=config_get},
        {.uri="/api/ptp/config",.method=HTTP_PUT,.handler=config_put},
        {.uri="/api/ptp/stats",.method=HTTP_GET,.handler=stats_get},
        {.uri="/api/ptp/clock",.method=HTTP_GET,.handler=clock_get},
        {.uri="/api/ptp/history",.method=HTTP_GET,.handler=history_get},
        {.uri="/api/ptp/peers",.method=HTTP_GET,.handler=peers_get},
        {.uri="/api/ptp/stats/reset",.method=HTTP_POST,.handler=stats_reset},
    };
    for (size_t i = 0; i < sizeof(routes)/sizeof(routes[0]); ++i) {
        esp_err_t err = httpd_register_uri_handler(server,&routes[i]);
        if (err != ESP_OK) return err;
    }
    return ESP_OK;
}
