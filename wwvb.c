#include "wwvb.h"
#include "generated/timezone_data.h"
#include <string.h>

#define NTP_UNIX_DELTA 2208988800ULL
#define NTP_FRACTION_SCALE (1ULL << 32)
#define MAX_ENVELOPE_GAP (NTP_FRACTION_SCALE / 20) /* 50 ms */

uint32_t wwvb_schedule_pack(wwvb_schedule_t s) {
    return s.start | (s.stop << 11) | ((uint32_t)s.enabled << 22);
}

wwvb_schedule_t wwvb_schedule_unpack(uint32_t packed) {
    return (wwvb_schedule_t){
        .start = packed & 0x7ffu,
        .stop = (packed >> 11) & 0x7ffu,
        .enabled = (packed >> 22) & 1u,
    };
}

static bool parse_hhmm(const char *p, unsigned *minute) {
    if (p[2] != ':') return false;
    for (unsigned i = 0; i < 5; ++i)
        if (i != 2 && (p[i] < '0' || p[i] > '9')) return false;
    unsigned hour = (p[0] - '0') * 10 + p[1] - '0';
    unsigned min = (p[3] - '0') * 10 + p[4] - '0';
    if (hour >= 24 || min >= 60) return false;
    *minute = hour * 60 + min;
    return true;
}

bool wwvb_schedule_parse_request(const char *request, wwvb_schedule_t *out) {
    static const char prefix[] = "PUT /api/wwvb/";
    if (!request || !out || strncmp(request, prefix, sizeof(prefix) - 1) != 0)
        return false;
    const char *p = request + sizeof(prefix) - 1;
    wwvb_schedule_t s = {0};
    if (strlen(p) < 24 || (p[0] != '0' && p[0] != '1') || p[1] != '/' ||
        p[7] != '/' || (strncmp(p + 13, " HTTP/1.1\r\n", 11) != 0 &&
            strncmp(p + 13, " HTTP/1.0\r\n", 11) != 0) ||
        !parse_hhmm(p + 2, &s.start) || !parse_hhmm(p + 8, &s.stop))
        return false;
    s.enabled = p[0] == '1';
    *out = s;
    return true;
}

int64_t wwvb_unix_time(uint32_t ntp_sec) {
    /* NTP era 0/1 is unambiguous within the embedded WWVB date range. */
    uint64_t extended = ntp_sec < NTP_UNIX_DELTA ? ntp_sec + NTP_FRACTION_SCALE : ntp_sec;
    return (int64_t)(extended - NTP_UNIX_DELTA);
}

bool wwvb_schedule_allows(wwvb_schedule_t s, int64_t utc, timezone_id_t zone) {
    if (!s.enabled || s.start >= 1440 || s.stop >= 1440) return false;
    if (s.start == s.stop) return true;
    int32_t offset;
    bool dst;
    if (utc < 946684800LL || utc >= 4102444800LL ||
        !timezone_get_offset(zone, utc, &offset, &dst)) return false;
    unsigned minute = (unsigned)((utc + offset) % 86400 / 60);
    return s.start < s.stop ? minute >= s.start && minute < s.stop
                            : minute >= s.start || minute < s.stop;
}

static void bcd(uint8_t *symbols, unsigned value, unsigned start, unsigned width) {
    for (unsigned i = 0; i < width; ++i)
        symbols[start + i] = (value & (1u << (width - 1 - i))) ? 5 : 2;
}

bool wwvb_encode_minute(int64_t utc, uint8_t symbols[WWVB_SECONDS_PER_FRAME]) {
    /* Bound the input before calendar conversion. The embedded DST rules
     * cover a shorter interval and determine the final supported dates. */
    if (utc < 946684800LL || utc >= 4102444800LL || utc % 60) return false;
    timezone_local_time_t date;
    timezone_id_t us_dst_zone;
    bool dst_today, dst_yesterday;
    int32_t offset;
    /* Denver time at noon UTC is after the US transition instant. The
     * WWVB bits represent today's and yesterday's post-transition state. */
    int64_t noon_utc = utc - utc % 86400 + 43200;
    if (!timezone_utc_to_local(utc, TIMEZONE_ID_UTC, &date) ||
        date.year < TZ_DATA_START_YEAR || date.year > TZ_DATA_END_YEAR ||
        !timezone_id_from_name("America/Denver", &us_dst_zone) ||
        !timezone_get_offset(us_dst_zone, noon_utc, &offset, &dst_today))
        return false;
    if (!timezone_get_offset(us_dst_zone, noon_utc - 86400, &offset, &dst_yesterday))
        dst_yesterday = dst_today; /* First day of the table is in standard time. */

    bool leap_year = date.year % 4 == 0 && (date.year % 100 != 0 || date.year % 400 == 0);
    static const uint16_t before_month[] = {0,31,59,90,120,151,181,212,243,273,304,334};
    unsigned day = before_month[date.month - 1] + date.day + (leap_year && date.month > 2);
    unsigned year = (unsigned)date.year % 100;
    memset(symbols, 2, WWVB_SECONDS_PER_FRAME);
    symbols[0] = 8;
    for (unsigned i = 9; i < WWVB_SECONDS_PER_FRAME; i += 10) symbols[i] = 8;
    bcd(symbols, (unsigned)date.min / 10, 1, 3);
    bcd(symbols, (unsigned)date.min % 10, 5, 4);
    bcd(symbols, (unsigned)date.hour / 10, 12, 2);
    bcd(symbols, (unsigned)date.hour % 10, 15, 4);
    bcd(symbols, day / 100, 22, 2);
    bcd(symbols, day / 10 % 10, 25, 4);
    bcd(symbols, day % 10, 30, 4);
    symbols[36] = symbols[38] = 5; /* Positive zero DUT1. */
    bcd(symbols, year / 10, 45, 4);
    bcd(symbols, year % 10, 50, 4);
    symbols[55] = leap_year ? 5 : 2;
    symbols[57] = dst_today ? 5 : 2;
    symbols[58] = dst_yesterday ? 5 : 2;
    return true;
}

bool wwvb_carrier(wwvb_t *s, bool gps_qualified, uint32_t ntp_sec, uint32_t fraction) {
    if (!gps_qualified) {
        s->active = false;
        s->previous_stamp = 0;
        return false;
    }
    uint64_t stamp = ((uint64_t)ntp_sec << 32) | fraction;
    if (s->active && stamp - s->previous_stamp > MAX_ENVELOPE_GAP)
        s->active = false;
    if (!s->previous_stamp || ntp_sec != (uint32_t)(s->previous_stamp >> 32)) {
        int64_t utc = wwvb_unix_time(ntp_sec);
        s->index = (uint8_t)(utc % WWVB_SECONDS_PER_FRAME);
        if (!s->index && s->minute_ntp != ntp_sec) {
            s->minute_ntp = ntp_sec;
            s->active = fraction <= MAX_ENVELOPE_GAP && wwvb_encode_minute(utc, s->symbols);
        }
    }
    s->previous_stamp = stamp;
    return s->active && fraction >= (uint32_t)(s->symbols[s->index] * NTP_FRACTION_SCALE / 10);
}
