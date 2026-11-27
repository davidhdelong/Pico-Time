#include "p4_broadcast.h"
#include <string.h>

uint32_t p4_broadcast_address(uint32_t ip, uint32_t netmask) {
    uint32_t hosts = ~netmask;
    uint32_t host = ip & hosts;
    /* A contiguous /1–/30 prefix has at least two usable host addresses. */
    if (!netmask || hosts < 3 || (hosts & (hosts + 1)) ||
        !host || host == hosts || !(ip >> 24) || ip >> 24 == 127 || ip >> 28 >= 14)
        return 0;
    return ip | hosts;
}

bool p4_broadcast_packet(const p4_clock_view_t *clock, uint8_t packet[48]) {
    const p4_sample_t *sample = &clock->sample;
    uint64_t tx;
    if (!sample->locked || sample->time.quality != SNTP_QUALITY_PPS ||
        sample->uncertainty.total_ns == UINT64_MAX ||
        clock->reference_s <= 0 || clock->reference_s > sample->time.unix_sec ||
        !p4_clock_stamp(clock, clock->now_ns, &tx) || !tx)
        return false;

    /* Budget for software send placement. LAN propagation and client receive
     * jitter are outside root dispersion and depend on the receiving path. */
    uint64_t dispersion = ntp_saturating_add(sample->uncertainty.total_ns, 5000000);
    memset(packet, 0, 48);
    ntp_response_header(packet, sample->time.quality, sample->time.quality,
        true, true, 0, dispersion, dispersion);
    packet[0] = (packet[0] & 0xf8u) | 5u;
    packet[2] = P4_BROADCAST_POLL;
    packet[3] = (uint8_t)-10;
    memcpy(packet + 12, "GPS", 4); /* Zero-padded stratum-1 reference ID. */
    ntp_write_u32(packet + 16, (uint32_t)(clock->reference_s + 2208988800LL));
    ntp_write_u32(packet + 40, (uint32_t)(tx >> 32));
    ntp_write_u32(packet + 44, (uint32_t)tx);
    return true;
}
