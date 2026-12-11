#pragma once
#include <stdint.h>
#include <stdbool.h>

#define P4_GPSDO_MIN_HZ 2000000u
#define P4_GPSDO_MAX_HZ 20000000u

static inline bool p4_gpsdo_frequency_valid(uint32_t hz) {
    return !hz || (hz >= P4_GPSDO_MIN_HZ && hz <= P4_GPSDO_MAX_HZ);
}

static inline uint32_t p4_gpsdo_target_hz(uint32_t hz, uint32_t period_ns) {
    if (!p4_gpsdo_frequency_valid(hz) || period_ns < 995000000u || period_ns > 1005000000u)
        return 0;
    return (uint32_t)(((uint64_t)hz * 1000000000ULL + period_ns/2) / period_ns);
}
