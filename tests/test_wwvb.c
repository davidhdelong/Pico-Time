#include "wwvb.h"
#include <assert.h>
#include <stdio.h>

#define NTP_OFFSET 2208988800ULL

static uint32_t fractional_ms(unsigned ms) {
    return (uint32_t)((uint64_t)ms * (1ULL << 32) / 1000);
}

static bool sample(wwvb_t *state, bool qualified, int64_t utc, unsigned ms) {
    return wwvb_carrier(state, qualified, (uint32_t)(utc + NTP_OFFSET), fractional_ms(ms));
}

static void schedule_test(void) {
    wwvb_schedule_t schedule;
    assert(wwvb_schedule_parse_request(
        "PUT /api/wwvb/1/22:00/06:00 HTTP/1.1\r\nHost: pico\r\n\r\n", &schedule));
    assert(schedule.enabled && schedule.start==1320 && schedule.stop==360);
    wwvb_schedule_t copy = wwvb_schedule_unpack(wwvb_schedule_pack(schedule));
    assert(copy.enabled && copy.start==1320 && copy.stop==360);
    assert(!wwvb_schedule_parse_request("GET /api/wwvb/1/22:00/06:00 HTTP/1.1\r\n", &copy));
    assert(!wwvb_schedule_parse_request("PUT /api/wwvb/1/24:00/06:00 HTTP/1.1\r\n", &copy));
    assert(!wwvb_schedule_parse_request("PUT /api/wwvb/1/22:00/06:60 HTTP/1.1\r\n", &copy));
    assert(!wwvb_schedule_parse_request("PUT /api/wwvb/1/22:00/", &copy));
    assert(!wwvb_schedule_parse_request("PUT /api/wwvb/1/22:00/06:00?x HTTP/1.1\r\n", &copy));
    assert(copy.enabled && copy.start==1320 && copy.stop==360);

    const int64_t midnight = 1772928000;
    assert(wwvb_schedule_allows(schedule, midnight+22*3600, TIMEZONE_ID_UTC));
    assert(wwvb_schedule_allows(schedule, midnight+6*3600-1, TIMEZONE_ID_UTC));
    assert(!wwvb_schedule_allows(schedule, midnight+6*3600, TIMEZONE_ID_UTC));
    assert(!wwvb_schedule_allows(schedule, midnight+22*3600-1, TIMEZONE_ID_UTC));

    timezone_id_t chicago;
    assert(timezone_id_from_name("America/Chicago", &chicago));
    schedule.start=120;
    schedule.stop=240;
    /* On the spring transition, 08:00 UTC jumps from 01:59 CST to 03:00 CDT. */
    assert(!wwvb_schedule_allows(schedule, midnight+8*3600-1, chicago));
    assert(wwvb_schedule_allows(schedule, midnight+8*3600, chicago));
    assert(!wwvb_schedule_allows(schedule, midnight+9*3600, chicago));
    schedule.stop=schedule.start;
    assert(wwvb_schedule_allows(schedule, midnight, chicago));
    schedule.enabled=false;
    assert(!wwvb_schedule_allows(schedule, midnight, chicago));
}

int main(void) {
    schedule_test();
    uint8_t symbols[60];
    assert(wwvb_encode_minute(1709250420, symbols)); /* 2024-02-29 23:47 UTC */
    /* Expected independent field layout: 47 minutes, 23 hours, day 060, year 24. */
    const unsigned ones[] = {1,6,7,8,12,17,18,26,27,36,38,47,51,55};
    for (unsigned i=0; i<60; ++i) {
        unsigned expected = i==0 || i%10==9 ? 8 : 2;
        for (unsigned j=0; j<sizeof(ones)/sizeof(*ones); ++j)
            if (i==ones[j]) expected=5;
        assert(symbols[i]==expected);
    }
    assert(!wwvb_encode_minute(1709250421,symbols));
    assert(!wwvb_encode_minute(4102444800LL,symbols));

    assert(wwvb_encode_minute(1772841600,symbols) && symbols[57]==2 && symbols[58]==2);
    assert(wwvb_encode_minute(1772928000,symbols) && symbols[57]==5 && symbols[58]==2);
    assert(wwvb_encode_minute(1773014400,symbols) && symbols[57]==5 && symbols[58]==5);
    assert(wwvb_encode_minute(1793491200,symbols) && symbols[57]==2 && symbols[58]==5);
    assert(wwvb_encode_minute(1793577600,symbols) && symbols[57]==2 && symbols[58]==2);

    wwvb_t state={0};
    const int64_t minute=1709250420;
    assert(!sample(&state,true,minute-10,950) && !state.active);
    assert(!sample(&state,true,minute,100) && !state.active);
    assert(!sample(&state,false,minute+60,0) && !state.active);
    const int64_t start=2085978480; /* Frame crosses the NTP era boundary. */
    assert(wwvb_encode_minute(start,symbols));
    for (unsigned sec=0; sec<60; ++sec)
        for (unsigned ms=0; ms<1000; ms+=10) {
            assert(sample(&state,true,start+sec,ms)==(ms>=symbols[sec]*100u));
            assert(state.active);
        }
    assert(!sample(&state,true,start+60,0) && state.active);
    assert(!sample(&state,true,start+60,75) && !state.active);
    assert(!sample(&state,true,start+60,0) && !state.active);
    assert(!sample(&state,true,start+120,0) && state.active);
    assert(!sample(&state,false,start+120,10) && !state.active);
    assert(!sample(&state,true,start+120,20) && !state.active);
    puts("WWVB UTC frame, DST transitions, pulse envelope, era rollover, signal loss and daily scheduling passed");
}
