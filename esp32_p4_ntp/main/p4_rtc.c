#include "p4_rtc.h"
#include <string.h>
#include <stdlib.h>
#define NS 1000000000ULL
static unsigned days(unsigned y, unsigned m) {
    static const unsigned n[] = {31,28,31,30,31,30,31,31,30,31,30,31};
    return n[m-1] + (m == 2 && y % 4 == 0);
}
static bool bcd(uint8_t v, unsigned max, unsigned *out) {
    if ((v & 15) > 9 || (v >> 4) > 9) return false;
    *out = (v >> 4) * 10u + (v & 15); return *out <= max;
}
static uint8_t enc(unsigned n) { return (uint8_t)((n / 10u) * 16u + n % 10u); }
bool p4_rtc_decode(const uint8_t v[7], int64_t *epoch) {
    unsigned sec, min, hour, date, month, year;
    if (!v || !epoch || (v[0] & 0x80) || (v[1] & 0x80) || (v[2] & 0x80) ||
        (v[3] & 0xf8) || v[3] < 1 || v[3] > 7 || (v[4] & 0xc0) || (v[5] & 0xe0) ||
        !bcd(v[0],59,&sec) || !bcd(v[1],59,&min) || !bcd(v[4],31,&date) ||
        !bcd(v[5],12,&month) || !bcd(v[6],99,&year) || !month || !date) return false;
    if (v[2] & 0x40) {
        if (!bcd(v[2] & 0x1f,12,&hour) || !hour) return false;
        hour = hour % 12 + ((v[2] & 0x20) ? 12 : 0);
    } else if (!bcd(v[2],23,&hour)) return false;
    year += 2000; if (date > days(year,month)) return false;
    int64_t n = 10957;
    for (unsigned y=2000; y<year; ++y) n += 365 + (y % 4 == 0);
    for (unsigned m=1; m<month; ++m) n += days(year,m);
    *epoch = (n + date - 1) * 86400 + hour * 3600 + min * 60 + sec;
    return true;
}
bool p4_rtc_encode(int64_t epoch, uint8_t v[7]) {
    if (!v || epoch < 946684800LL || epoch >= 4102444800LL) return false;
    int64_t n = epoch / 86400 - 10957; unsigned y=2000,m=1;
    while (n >= (int64_t)(365 + (y % 4 == 0))) { n -= 365 + (y % 4 == 0); ++y; }
    while (n >= days(y,m)) { n -= days(y,m); ++m; }
    v[0]=enc(epoch%60);v[1]=enc(epoch/60%60);v[2]=enc(epoch/3600%24);
    v[3]=(uint8_t)((epoch/86400+4)%7+1);v[4]=enc((unsigned)n+1);v[5]=enc(m);v[6]=enc(y-2000);
    return true;
}
bool p4_rtc_read(const p4_rtc_bus_t *b, p4_rtc_registers_t *out) {
    uint8_t v[19]; if (!b->read(b->ctx,0,v,sizeof(v))) return false;
    memset(out,0,sizeof(*out));out->control=v[14];out->status=v[15];out->aging=(int8_t)v[16];
    out->temperature=(int8_t)v[17]+(v[18]>>6)*0.25;
    out->calendar_valid=p4_rtc_decode(v,&out->epoch_s);return true;
}
bool p4_rtc_configure(const p4_rtc_bus_t *b) {
    uint8_t v[2],check[2]; if (!b->read(b->ctx,14,v,2)) return false;
    /* Enable oscillator/battery SQW, 1 Hz, no alarm IRQ; preserve CONV. */
    v[0]=(uint8_t)((v[0]&0x20)|0x40);v[1]=rtc_status_output_bits(v[1],true);
    return b->write(b->ctx,14,v,2) && b->read(b->ctx,14,check,2) &&
        (check[0]&0xdf)==0x40 && (check[1]&8)!=0;
}
bool p4_rtc_set_calendar(const p4_rtc_bus_t *b, int64_t epoch) {
    uint8_t v[7];p4_rtc_registers_t check;
    if (!p4_rtc_encode(epoch,v) || !b->write(b->ctx,0,v,7) || !p4_rtc_read(b,&check) ||
        !check.calendar_valid || check.epoch_s < epoch || check.epoch_s > epoch+1) return false;
    /* Only a verified calendar write may clear OSF. Preserve alarm flags and EN32k. */
    uint8_t status=(check.status & 0x0c)|3;
    return b->write(b->ctx,15,&status,1) && b->read(b->ctx,15,&status,1) && !(status&0x80);
}
void p4_rtc_invalidate(p4_rtc_t *r) {
    memset(&r->phase,0,sizeof(r->phase));memset(&r->frequency,0,sizeof(r->frequency));
    r->polarity_known=false;r->edge_ns=r->reference_ns=r->reference_pps_ns=0;
    r->bad_phase=0;r->period_ns=0;
}
void p4_rtc_update(p4_rtc_t *r, const p4_rtc_registers_t *v, bool ok, uint64_t now) {
    r->present=ok;
    if (!ok) { ++r->i2c_errors;r->calendar_valid=false;p4_rtc_invalidate(r);return; }
    r->osf=(v->status&0x80)!=0;r->aging=v->aging;r->temperature=v->temperature;
    r->calendar_valid=v->calendar_valid && !r->osf && !(v->control&0x80);
    r->calendar_s=v->epoch_s;r->calendar_ns=now;
    if (!r->calendar_valid || (v->control&0x9c)) p4_rtc_invalidate(r);
}
bool p4_rtc_qualified(const p4_rtc_t *r, uint64_t now) {
    return r->present && r->calendar_valid && !r->osf && r->phase.qualified &&
        timing_edge_fresh(now,r->edge_ns,2500000000ULL) &&
        timing_edge_fresh(now,r->calendar_ns,2500000000ULL) && r->period_ns;
}
void p4_rtc_edge(p4_rtc_t *r,uint64_t ns,bool high,bool locked,uint64_t pps,
                 int64_t epoch,uint32_t period,uint32_t samples,uint64_t error) {
    r->raw_edge_ns=ns;
    if (!r->present || !r->calendar_valid || r->osf || (r->polarity_known && r->polarity!=high)) return;
    bool reference=locked && samples>=60 && pps!=r->reference_pps_ns && ns>=pps && ns-pps<1500000000ULL;
    if (!reference && !r->phase.qualified) return;
    int64_t phase=0;
    if (reference) {
        int64_t raw=(int64_t)(ns-pps);if (raw>500000000LL) raw-=1000000000LL;
        phase=(int64_t)((double)raw*1e9/period);
        if (!r->polarity_known && llabs(phase)>RTC_PHASE_DISCOVERY_NS) return;
        if (!rtc_phase_observe(&r->phase,phase)) {
            if (++r->bad_phase>=3) p4_rtc_invalidate(r);
            return;
        }
        r->bad_phase=0;r->polarity=high;r->polarity_known=true;
    }
    if (r->edge_ns) {
        uint64_t delta=ns-r->edge_ns;
        if (ns<=r->edge_ns || delta<995000000ULL || delta>1005000000ULL) {p4_rtc_invalidate(r);return;}
        r->period_ns=r->period_ns ? (uint32_t)((int64_t)r->period_ns+((int64_t)delta-r->period_ns)/64) : (uint32_t)delta;
    }
    if (reference) {
        if (r->reference_ns && ns-r->reference_ns>2500000000ULL) memset(&r->frequency,0,sizeof(r->frequency));
        rtc_frequency_observe(&r->frequency,ns,phase);
        r->reference_pps_ns=pps;r->epoch_s=epoch+(phase<0);
        if (r->phase.qualified) {r->reference_ns=ns;r->reference_s=epoch;r->reference_error_ns=error;}
    } else ++r->epoch_s;
    r->edge_ns=ns;
}
