#include "p4_ptp_core.h"

#include <string.h>

#define NS ((int64_t)P4_PTP_NS)
#define DAY 86400LL
#define GPS_EPOCH 315964800LL
#define PTP_UNICAST_FLAG (1u << 2)

const uint8_t p4_ptp_multicast[6] = {1, 0x1b, 0x19, 0, 0, 0};
_Static_assert(sizeof(struct ptp_header_s) == 34 && sizeof(struct ptp_announce_s) == 64 &&
               sizeof(struct ptp_delay_resp_s) == 54 && sizeof(struct ptp_sync_s) == 44,
               "upstream PTP wire layout changed");

p4_ptp_config_t p4_ptp_defaults(void) {
    return (p4_ptp_config_t){
        .automatic = 1, .priority1 = 128, .priority2 = 100, .log_sync = -3,
        .announce_timeout = 3, .holdover_s = 300, .max_error_ns = 1000000,
    };
}

bool p4_ptp_config_valid(const p4_ptp_config_t *c) {
    return (unsigned)c->enabled <= 1 && (unsigned)c->automatic <= 1 &&
           (unsigned)c->minor_version <= 1 &&
           (unsigned)c->domain <= 127 && (unsigned)c->priority1 <= 255 &&
           (unsigned)c->priority2 <= 255 && c->log_sync >= -3 && c->log_sync <= 1 &&
           c->log_announce >= -1 && c->log_announce <= 4 &&
           c->announce_timeout >= 2 && c->announce_timeout <= 10 &&
           c->log_delay >= 0 && c->log_delay <= 5 &&
           c->antenna_ns >= 0 && c->antenna_ns <= 100000 &&
           c->input_ns >= -100000 && c->input_ns <= 100000 &&
           c->rx_ns >= -100000 && c->rx_ns <= 100000 &&
           c->tx_ns >= -100000 && c->tx_ns <= 100000 &&
           (unsigned)c->holdover_s <= 3600 &&
           c->max_error_ns >= 1000 && c->max_error_ns <= 10000000 &&
           (c->utc_offset == 0 ? c->utc_valid_until == 0 :
            c->utc_offset >= 19 && c->utc_offset <= 99 && c->utc_valid_until >= P4_PTP_MIN_EPOCH);
}

static uint32_t le(const uint8_t *p, unsigned n) {
    uint32_t result = 0;
    for (unsigned i = 0; i < n; ++i) result |= (uint32_t)p[i] << (i * 8);
    return result;
}

bool p4_ptp_timels(const uint8_t *p, size_t n, int64_t utc, p4_ptp_leap_t *out) {
    if (n != 24 || p[4] != 0 || !(p[23] & 1) || p[8] < 1 || p[8] > 8 ||
        utc < P4_PTP_MIN_EPOCH || utc >= P4_PTP_MAX_EPOCH || p[9] > 80) return false;
    p4_ptp_leap_t ls = {.offset = p[9] + 19, .observed_epoch = utc, .valid_until = utc + 30 * DAY};
    int32_t remaining = (int32_t)le(p + 12, 4);
    int8_t change = (int8_t)p[11];
    if ((p[23] & 2) && (change == 1 || change == -1) && remaining >= -2 && remaining <= 185 * DAY) {
        uint32_t week = le(p + 16, 2), day = le(p + 18, 2);
        if (p[10] < 2 || p[10] > 7) return false;
        if (p[10] == 4) ++day; /* BeiDou numbers days from zero. */
        if (day < 1 || day > 7) return false;
        int64_t boundary = GPS_EPOCH + (week * 7LL + day) * DAY;
        int64_t discrepancy = boundary - utc - remaining;
        if (discrepancy < -60 || discrepancy > 60) return false; /* Reject a rolled-over week. */
        ls.event_epoch = boundary;
        ls.change = change;
        if (ls.valid_until > boundary) ls.valid_until = boundary;
    }
    *out = ls;
    return true;
}

int p4_ptp_offset(const p4_ptp_config_t *cfg, const p4_ptp_leap_t *ls, int64_t utc) {
    if (utc < P4_PTP_MIN_EPOCH || utc >= P4_PTP_MAX_EPOCH) return 0;
    if (ls->event_epoch && utc >= ls->event_epoch - 2) return 0;
    if (ls->offset && utc >= ls->observed_epoch - 2 && utc < ls->valid_until) return ls->offset;
    if (ls->offset && utc >= ls->valid_until && ls->offset != cfg->utc_offset) return 0;
    return utc < cfg->utc_valid_until ? cfg->utc_offset : 0;
}

int p4_ptp_leap_flag(const p4_ptp_leap_t *ls, int64_t utc) {
    return ls->event_epoch > utc && ls->event_epoch - utc <= DAY ?
           (ls->change > 0 ? 1 : 2) : 0;
}

bool p4_ptp_stamp(const p4_clock_view_t *v, uint64_t event, int offset, p4_ptp_stamp_t *out) {
    if (!v->sample.time.valid || offset < 19 || offset > 99 ||
        !(v->utc_rate >= 0.999 && v->utc_rate <= 1.001) ||
        v->sample.time.unix_sec < P4_PTP_MIN_EPOCH || v->sample.time.unix_sec >= P4_PTP_MAX_EPOCH)
        return false;
    uint64_t magnitude = event >= v->now_ns ? event - v->now_ns : v->now_ns - event;
    if (magnitude > P4_PTP_EVENT_MAX_AGE_NS) return false;
    int64_t delta = event >= v->now_ns ? (int64_t)magnitude : -(int64_t)magnitude;
    int64_t rate_ppb = (int64_t)((v->utc_rate - 1.0) * 1e9);
    int64_t ns = (int64_t)((v->sample.time.fraction * P4_PTP_NS) >> 32) + delta + delta * rate_ppb / NS;
    int64_t s = v->sample.time.unix_sec + offset;
    if (ns < 0) { ns += NS; --s; }
    if (ns >= NS) { ns -= NS; ++s; }
    *out = (p4_ptp_stamp_t){s, (uint32_t)ns};
    return true;
}

static bool timing_qualified(const p4_clock_view_t *view) {
    return view->sample.time.valid && (view->sample.time.quality == SNTP_QUALITY_PPS ||
                                      view->sample.time.quality == SNTP_QUALITY_RTC_SQW);
}

static bool same_reference(const p4_clock_view_t *a, const p4_clock_view_t *b) {
    return a->generation == b->generation && a->phase_generation == b->phase_generation &&
           a->sample.time.quality == b->sample.time.quality;
}

void p4_ptp_publish_model(p4_ptp_timeline_t *t, const p4_clock_view_t *view, int offset) {
    if (!timing_qualified(view) || offset < 19 || offset > 99) {
        t->count = 0;
        return;
    }
    if (t->count) {
        const p4_clock_view_t *latest = &t->views[(t->next + P4_PTP_MODELS - 1) % P4_PTP_MODELS];
        if (offset != t->utc_offset || !same_reference(view, latest) || view->now_ns < latest->now_ns)
            t->count = 0;
        else if (view->now_ns == latest->now_ns)
            return;
    }
    t->utc_offset = offset;
    t->views[t->next] = *view;
    t->next = (t->next + 1) % P4_PTP_MODELS;
    if (t->count < P4_PTP_MODELS) ++t->count;
}

const p4_clock_view_t *p4_ptp_event_model(const p4_ptp_timeline_t *t, const p4_clock_view_t *current,
                                        uint64_t event, int offset) {
    if (!timing_qualified(current) || t->utc_offset != offset) return NULL;
    for (unsigned i = 0; i < t->count; ++i) {
        const p4_clock_view_t *view = &t->views[(t->next + P4_PTP_MODELS - 1 - i) % P4_PTP_MODELS];
        if (!same_reference(view, current)) return NULL;
        if (view->now_ns <= event)
            return event - view->now_ns <= P4_PTP_EVENT_MAX_AGE_NS ? view : NULL;
    }
    return NULL;
}

void p4_ptp_identity(const uint8_t mac[6], uint8_t id[8]) {
    memcpy(id, mac, 3);
    id[3] = 0xff;
    id[4] = 0xfe;
    memcpy(id + 5, mac + 3, 3);
}

uint64_t p4_ptp_interval(int log) {
    if (log < -7 || log > 7) return 0;
    return log < 0 ? P4_PTP_NS >> -log : P4_PTP_NS << log;
}
uint16_t p4_ptp_get16(const uint8_t b[2]) { return (uint16_t)((b[0] << 8) | b[1]); }
void p4_ptp_put16(uint8_t b[2], uint16_t value) { b[0] = value >> 8; b[1] = value; }

void p4_ptp_encode_stamp(uint8_t b[10], p4_ptp_stamp_t stamp) {
    uint64_t sec = (uint64_t)stamp.seconds;
    for (unsigned i = 0; i < 6; ++i) b[5-i] = (uint8_t)(sec >> (i * 8));
    for (unsigned i = 0; i < 4; ++i) b[9-i] = (uint8_t)(stamp.nanoseconds >> (i * 8));
}

static bool supported_header(uint8_t type, uint8_t version, uint8_t minor_sdo_id) {
    /* The port shares SDO 0 with the IEEE 1588-2008 transportSpecific 0 profile. */
    return !(type >> 4) && (version == 0x02 || (version == 0x12 && minor_sdo_id == 0));
}

static bool valid_tlv_lengths(const uint8_t *data, size_t size) {
    while (size) {
        if (size < 4) return false;
        size_t value_size = p4_ptp_get16(data + 2);
        if ((value_size & 1) || value_size > size - 4) return false;
        data += 4 + value_size;
        size -= 4 + value_size;
    }
    return true;
}

bool p4_ptp_parse(const uint8_t *f, size_t size, const uint8_t mac[6], uint8_t domain,
                  struct ptp_header_s *h) {
    if (size < 14 + sizeof(*h) || p4_ptp_get16(f + 12) != P4_PTP_ETHERTYPE) return false;
    bool multicast = !memcmp(f, p4_ptp_multicast, 6);
    if ((!multicast && memcmp(f, mac, 6)) || (f[6] & 1) ||
        memcmp(f + 6, mac, 6) == 0) return false;
    memcpy(h, f + 14, sizeof(*h));
    size_t length = p4_ptp_get16(h->messagelength);
    if (!supported_header(h->messagetype, h->version, h->reserved1) || h->domain != domain ||
        length < sizeof(*h) || length > size - 14 || !p4_ptp_get16(h->sourceportindex))
        return false;
    switch (h->messagetype) {
    case PTP_MSGTYPE_SYNC: return length == sizeof(struct ptp_sync_s);
    case PTP_MSGTYPE_FOLLOW_UP: return length == sizeof(struct ptp_follow_up_s);
    case PTP_MSGTYPE_ANNOUNCE:
        return length >= sizeof(struct ptp_announce_s) &&
               valid_tlv_lengths(f + 14 + sizeof(struct ptp_announce_s),
                                 length - sizeof(struct ptp_announce_s));
    case PTP_MSGTYPE_DELAY_REQ:
        /* The port implements multicast E2E only (IEEE 1588-2019 16.9.3). */
        return multicast && !(h->flags[0] & PTP_UNICAST_FLAG) &&
               length == sizeof(struct ptp_delay_req_s);
    case PTP_MSGTYPE_DELAY_RESP: return length == sizeof(struct ptp_delay_resp_s);
    case 12: return length >= 44; /* Signaling */
    case 13: return length >= 48; /* Management */
    default: return false;
    }
}

void p4_ptp_header(struct ptp_header_s *h, uint8_t type, size_t size,
                   const p4_ptp_config_t *cfg, const uint8_t id[8], uint16_t seq) {
    *h = (struct ptp_header_s){
        .messagetype = type, .version = (uint8_t)(2 | (cfg->minor_version << 4)), .domain = cfg->domain,
    };
    p4_ptp_put16(h->messagelength, (uint16_t)size);
    memcpy(h->sourceidentity, id, 8);
    p4_ptp_put16(h->sourceportindex, 1);
    p4_ptp_put16(h->sequenceid, seq);
    switch (type) {
    case PTP_MSGTYPE_SYNC:
        h->flags[0] = PTP_FLAGS0_TWOSTEP;
        h->logmessageinterval = cfg->log_sync;
        break;
    case PTP_MSGTYPE_FOLLOW_UP: h->controlfield = 2; h->logmessageinterval = cfg->log_sync; break;
    case PTP_MSGTYPE_DELAY_RESP: h->controlfield = 3; h->logmessageinterval = cfg->log_delay; break;
    default: h->controlfield = 5; h->logmessageinterval = cfg->log_announce; break;
    }
    if (cfg->minor_version) h->controlfield = 0; /* IEEE 1588-2019 Layer 2 */
}

void p4_ptp_announce(struct ptp_announce_s *m, const p4_ptp_config_t *c,
                     const p4_ptp_dataset_t *d, uint16_t seq, int offset, unsigned flags, bool locked) {
    memset(m, 0, sizeof(*m));
    p4_ptp_header(&m->header, PTP_MSGTYPE_ANNOUNCE, sizeof(*m), c, d->identity, seq);
    m->header.flags[1] = flags;
    p4_ptp_put16(m->utcoffset, (uint16_t)offset);
    m->gm_priority1 = d->priority1;
    m->gm_priority2 = d->priority2;
    m->gm_quality[0] = d->clock_class;
    m->gm_quality[1] = d->accuracy;
    p4_ptp_put16(m->gm_quality + 2, d->variance);
    memcpy(m->gm_identity, d->identity, 8);
    m->timesource = locked ? 0x20 : 0xa0; /* GPS / internal oscillator */
}

/* Dataset ordering adapted from Espressif esp_ptp 0.1.0 / NuttX ptpd
 * is_better_clock(), Apache-2.0. See ptp_upstream/LICENSE and NOTICE. */
static int rank(const p4_ptp_dataset_t *a, const p4_ptp_dataset_t *b) {
    if (a->priority1 != b->priority1) return a->priority1 - b->priority1;
    if (a->clock_class != b->clock_class) return a->clock_class - b->clock_class;
    if (a->accuracy != b->accuracy) return a->accuracy - b->accuracy;
    if (a->variance != b->variance) return a->variance - b->variance;
    if (a->priority2 != b->priority2) return a->priority2 - b->priority2;
    return memcmp(a->identity, b->identity, 8);
}

static bool expired(const p4_ptp_peer_t *p, uint64_t now, uint8_t timeout) {
    unsigned intervals = p->count == 1 ? 4 : timeout;
    return p->count && (now < p->last_ns || now - p->last_ns >= p->interval_ns * intervals);
}
static void expire(p4_ptp_election_t *e, uint64_t now, uint8_t timeout) {
    for (size_t i = 0; i < P4_PTP_PEERS; ++i) {
        if (expired(&e->peers[i], now, timeout)) {
            e->timeouts += e->peers[i].count >= 2;
            e->peers[i].count = 0;
        }
    }
}

bool p4_ptp_foreign(p4_ptp_election_t *e, const struct ptp_announce_s *m, uint64_t now,
                    uint8_t timeout, const uint8_t local[8]) {
    uint16_t steps = p4_ptp_get16(m->stepsremoved);
    uint64_t interval = p4_ptp_interval((int8_t)m->header.logmessageinterval);
    if (steps >= 255 || !interval || m->gm_quality[0] < 6 || m->gm_quality[0] == 255 ||
        !memcmp(m->gm_identity, (uint8_t[8]){0}, 8) || !memcmp(m->header.sourceidentity, (uint8_t[8]){0}, 8) ||
        !memcmp(m->gm_identity, local, 8) || !memcmp(m->header.sourceidentity, local, 8))
        return false;
    expire(e, now, timeout);
    uint8_t port[10];
    memcpy(port, m->header.sourceidentity, 8);
    memcpy(port + 8, m->header.sourceportindex, 2);
    p4_ptp_peer_t *slot = NULL;
    for (size_t i = 0; i < P4_PTP_PEERS; ++i) {
        p4_ptp_peer_t *p = &e->peers[i];
        if (p->count && !memcmp(p->port, port, 10)) { slot = p; break; }
        if (!p->count && !slot) slot = p;
    }
    if (!slot) { ++e->drops; return false; }
    uint16_t seq = p4_ptp_get16(m->header.sequenceid);
    if (slot->count) {
        uint16_t advance = seq - slot->sequence;
        if (!advance || advance >= 0x8000) return false;
        if (memcmp(slot->dataset.identity, m->gm_identity, 8)) slot->count = 0;
    }
    slot->dataset = (p4_ptp_dataset_t){.priority1 = m->gm_priority1,
        .priority2 = m->gm_priority2, .clock_class = m->gm_quality[0], .accuracy = m->gm_quality[1],
        .variance = p4_ptp_get16(m->gm_quality + 2), .steps = steps};
    memcpy(slot->dataset.identity, m->gm_identity, 8);
    memcpy(slot->port, port, 10);
    slot->sequence = seq;
    slot->last_ns = now;
    slot->interval_ns = interval;
    if (slot->count < 2) ++slot->count;
    return true;
}

const p4_ptp_peer_t *p4_ptp_elect(p4_ptp_election_t *e, const p4_ptp_dataset_t *local,
                                  uint64_t now, uint8_t timeout) {
    expire(e, now, timeout);
    const p4_ptp_peer_t *best = NULL;
    for (size_t i = 0; i < P4_PTP_PEERS; ++i) {
        const p4_ptp_peer_t *p = &e->peers[i];
        if (p->count < 2 || (local && rank(&p->dataset, local) >= 0)) continue;
        if (!best) { best = p; continue; }
        if (memcmp(p->dataset.identity, best->dataset.identity, 8) == 0) {
            if (p->dataset.steps < best->dataset.steps ||
                (p->dataset.steps == best->dataset.steps && memcmp(p->port, best->port, 10) < 0))
                best = p;
        } else if (rank(&p->dataset, &best->dataset) < 0) best = p;
    }
    return best;
}

p4_ptp_state_t p4_ptp_select(bool valid, bool locked, bool rtc, bool had_lock,
    bool map_valid, bool date_conflict, bool frequency_warming_up, int offset, uint64_t bound,
    uint32_t error_limit, uint64_t holdover_age, uint32_t holdover_s) {
    if (!valid || !map_valid) return had_lock ? REACQUIRING : ACQUIRING;
    if (date_conflict || !offset) return DEGRADED;
    /* The startup bound crosses the limit between consecutive PPS edges.
     * Wait for the normal uncertainty model before qualifying GNSS for PTP. */
    if (locked && frequency_warming_up) return had_lock ? REACQUIRING : ACQUIRING;
    if (bound > error_limit) return DEGRADED;
    if (locked) return GNSS_LOCKED;
    if (had_lock && rtc && holdover_age < (uint64_t)holdover_s * P4_PTP_NS) return HOLDOVER;
    if (had_lock && rtc) return DEGRADED;
    return had_lock ? REACQUIRING : ACQUIRING;
}

int32_t p4_ptp_anchor_step(int32_t applied, int64_t candidate, bool valid)
{
    const int32_t max_anchor_ns = 500;
    const int32_t max_step_ns = 25;
    int32_t target = valid && candidate >= -max_anchor_ns && candidate <= max_anchor_ns
        ? (int32_t)candidate : 0;
    if (target - applied > max_step_ns) return applied + max_step_ns;
    if (applied - target > max_step_ns) return applied - max_step_ns;
    return target;
}

uint8_t p4_ptp_accuracy(p4_ptp_state_t state, uint64_t uncertainty) {
    /* Always round upward. Use a 1 ms floor until PHY and cabling have been
     * characterized, and withdraw the accuracy claim during holdover. */
    if (state != GNSS_LOCKED) return 0xfe;
    if (uncertainty <= 1000000) return 0x29;
    if (uncertainty <= 2500000) return 0x2a;
    if (uncertainty <= 10000000) return 0x2b;
    return 0xfe;
}

size_t p4_ptp_management_reply(const uint8_t *message, size_t length, const p4_ptp_config_t *cfg,
    const p4_ptp_dataset_t *local, p4_ptp_port_state_t port_state, int utc_offset, uint8_t flags,
    bool locked, uint8_t reply[P4_PTP_MANAGEMENT_REPLY_MAX]) {
    enum {
        TARGET = 34, STARTING_HOPS = 44, REMAINING_HOPS = 45, ACTION = 46,
        TLV_TYPE = 48, TLV_LENGTH = 50, ID = 52, DATA = 54,
        MANAGEMENT_TLV = 1, ERROR_TLV = 2, GET = 0, RESPONSE = 2,
        DEFAULT_DATA_SET = 0x2000, TIME_PROPERTIES_DATA_SET = 0x2003, PORT_DATA_SET = 0x2004,
        NOT_SUPPORTED = 6,
    };
    /* Permit zero-filled GET data for clients that reserve the dataset size.
     * Allow a single TLV and require a query addressed to this exact clock. */
    if (length < DATA || length > P4_PTP_MANAGEMENT_REPLY_MAX ||
        message[0] != P4_PTP_MANAGEMENT || !supported_header(message[0], message[1], message[5]) ||
        message[4] != cfg->domain ||
        p4_ptp_get16(message + 2) != length || message[ACTION] != GET || message[ACTION + 1] ||
        memcmp(message + TARGET, local->identity, 8) != 0 ||
        p4_ptp_get16(message + TARGET + 8) != 1 ||
        message[REMAINING_HOPS] > message[STARTING_HOPS] ||
        p4_ptp_get16(message + TLV_TYPE) != MANAGEMENT_TLV ||
        p4_ptp_get16(message + TLV_LENGTH) != length - ID || (length & 1)) return 0;
    for (size_t i = DATA; i < length; ++i) if (message[i]) return 0;

    uint16_t id = p4_ptp_get16(message + ID);
    memset(reply, 0, P4_PTP_MANAGEMENT_REPLY_MAX);
    uint8_t *data = reply + DATA;
    unsigned size;
    switch (id) {
    case DEFAULT_DATA_SET:
        data[0] = 1; /* twoStepFlag */
        p4_ptp_put16(data + 2, 1);
        data[4] = local->priority1;
        data[5] = local->clock_class;
        data[6] = local->accuracy;
        p4_ptp_put16(data + 7, local->variance);
        data[9] = local->priority2;
        memcpy(data + 10, local->identity, 8);
        data[18] = (uint8_t)cfg->domain;
        size = 20;
        break;
    case TIME_PROPERTIES_DATA_SET:
        /* Passive has a local reference but does not inherit the elected GM's dataset. */
        if (port_state == P4_PTP_PORT_MASTER) {
            p4_ptp_put16(data, (uint16_t)utc_offset);
            data[2] = flags;
        }
        data[3] = port_state == P4_PTP_PORT_MASTER && locked ? 0x20 : 0xa0;
        size = 4;
        break;
    case PORT_DATA_SET:
        memcpy(data, local->identity, 8);
        p4_ptp_put16(data + 8, 1);
        data[10] = (uint8_t)port_state;
        data[11] = (uint8_t)cfg->log_delay;
        data[20] = (uint8_t)cfg->log_announce;
        data[21] = (uint8_t)cfg->announce_timeout;
        data[22] = (uint8_t)cfg->log_sync;
        data[23] = 1; /* E2E */
        data[25] = 2; /* Table 90 reserves the high nibble in PORT_DATA_SET. */
        size = 26;
        break;
    default:
        size = 6; /* Error TLV value is 8 bytes, including the error code at ID. */
        break;
    }

    struct ptp_header_s header;
    p4_ptp_header(&header, P4_PTP_MANAGEMENT, DATA + size, cfg, local->identity,
                  p4_ptp_get16(message + 30));
    header.flags[0] = PTP_UNICAST_FLAG;
    if (!cfg->minor_version) header.controlfield = 4;
    header.logmessageinterval = 0x7f;
    memcpy(reply, &header, sizeof(header));
    memcpy(reply + TARGET, message + 20, 10); /* Request sourcePortIdentity. */
    reply[STARTING_HOPS] = reply[REMAINING_HOPS] = message[STARTING_HOPS] - message[REMAINING_HOPS];
    reply[ACTION] = RESPONSE;
    p4_ptp_put16(reply + TLV_LENGTH, (uint16_t)(size + 2));
    if (id == DEFAULT_DATA_SET || id == TIME_PROPERTIES_DATA_SET || id == PORT_DATA_SET) {
        p4_ptp_put16(reply + TLV_TYPE, MANAGEMENT_TLV);
        p4_ptp_put16(reply + ID, id);
    } else {
        p4_ptp_put16(reply + TLV_TYPE, ERROR_TLV);
        p4_ptp_put16(reply + ID, NOT_SUPPORTED);
        p4_ptp_put16(data, id);
    }
    return DATA + size;
}
