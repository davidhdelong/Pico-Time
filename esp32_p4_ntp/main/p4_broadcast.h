#pragma once

#include "p4_clock.h"

#define P4_BROADCAST_POLL 6u
#define P4_BROADCAST_INTERVAL_S (1u << P4_BROADCAST_POLL)

/* IPv4 arguments and result are in host byte order. Zero means no broadcast. */
uint32_t p4_broadcast_address(uint32_t ip, uint32_t netmask);
bool p4_broadcast_packet(const p4_clock_view_t *clock, uint8_t packet[48]);
