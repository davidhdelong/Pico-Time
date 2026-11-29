#ifndef PICO_TIME_WWVB_H
#define PICO_TIME_WWVB_H

#include "timezone_lookup.h"
#include <stdbool.h>
#include <stdint.h>

#define WWVB_SECONDS_PER_FRAME 60u

typedef struct {
    unsigned start, stop;
    bool enabled;
} wwvb_schedule_t;

uint32_t wwvb_schedule_pack(wwvb_schedule_t schedule);
wwvb_schedule_t wwvb_schedule_unpack(uint32_t packed);
bool wwvb_schedule_parse_request(const char *request, wwvb_schedule_t *schedule);
bool wwvb_schedule_allows(wwvb_schedule_t schedule, int64_t utc, timezone_id_t zone);
int64_t wwvb_unix_time(uint32_t ntp_sec);

typedef struct {
    uint32_t minute_ntp;
    uint64_t previous_stamp;
    uint8_t index;
    uint8_t symbols[WWVB_SECONDS_PER_FRAME];
    bool active;
} wwvb_t;

/* Legacy amplitude format, with one reduced-carrier duration per UTC second
 * expressed in tenths of a second. */
bool wwvb_encode_minute(int64_t utc, uint8_t symbols[WWVB_SECONDS_PER_FRAME]);

/* Returns true for full carrier. False means either a reduced symbol or idle.
 * Feed the same monotonic UTC sample used by the appliance presentation path. */
bool wwvb_carrier(wwvb_t *state, bool gps_qualified, uint32_t ntp_sec, uint32_t fraction);

#endif
