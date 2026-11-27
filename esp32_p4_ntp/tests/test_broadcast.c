#include "p4_broadcast.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>

int main(void) {
    const uint32_t ip = 0x0afe000b; /* 10.254.0.11 */
    assert(p4_broadcast_address(ip, 0xffffff00) == 0x0afe00ff);
    assert(p4_broadcast_address(0xc0000221, 0xffffffe0) == 0xc000023f);
    assert(p4_broadcast_address(ip, 0) == 0);
    assert(p4_broadcast_address(ip, 0xfffffffe) == 0);
    assert(p4_broadcast_address(ip, 0xffffffff) == 0);
    assert(p4_broadcast_address(ip, 0xfffffffa) == 0);
    assert(p4_broadcast_address(ip & 0xffffff00, 0xffffff00) == 0);
    assert(p4_broadcast_address(ip | 0xff, 0xffffff00) == 0);
    assert(p4_broadcast_address(0xe0000001, 0xffffff00) == 0);
    assert(p4_broadcast_address(0x7f000001, 0xff000000) == 0);

    p4_clock_view_t clock = {
        .now_ns = 10000000000, .utc_rate = 1, .reference_s = 1,
        .sample = {
            .time = {.unix_sec = 2, .fraction = 0x80000000,
                .quality = SNTP_QUALITY_PPS, .valid = true},
            .uncertainty = {.total_ns = 120000}, .locked = true,
        },
    };
    uint8_t packet[48];
    assert(p4_broadcast_packet(&clock, packet));
    const uint8_t expected[48] = {
        0x25, 1, 6, 0xf6, 0, 0, 0, 0, 0, 0, 1, 0x50, 'G', 'P', 'S', 0,
        0x83, 0xaa, 0x7e, 0x81, 0, 0, 0, 0,
        [40] = 0x83, 0xaa, 0x7e, 0x82, 0x80, 0, 0, 0,
    };
    assert(!memcmp(packet, expected, sizeof(packet)));
    clock.sample.locked = false;
    assert(!p4_broadcast_packet(&clock, packet));
    clock.sample.time.quality = SNTP_QUALITY_RTC_SQW;
    assert(!p4_broadcast_packet(&clock, packet));
    clock.sample.locked = true;
    clock.sample.time.quality = SNTP_QUALITY_PPS;
    clock.sample.uncertainty.total_ns = UINT64_MAX;
    assert(!p4_broadcast_packet(&clock, packet));
    clock.sample.uncertainty.total_ns = 120000;
    clock.reference_s = clock.sample.time.unix_sec + 1;
    assert(!p4_broadcast_packet(&clock, packet));
    puts("P4 NTP broadcast address, exact packet and qualification checks passed");
}
