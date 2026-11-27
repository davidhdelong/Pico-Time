#include "p4_rtc.h"
#include <string.h>
#include <stdlib.h>
#include <math.h>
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
    /* Oscillator on, INTCN=1 with both alarms disabled: no SQW output.
     * Enable the independent 32k output; preserve CONV and status flags. */
    v[0]=(uint8_t)((v[0]&0x20)|0x04);v[1]=rtc_status_output_bits(v[1],true);
    return b->write(b->ctx,14,v,2) && b->read(b->ctx,14,check,2) &&
        (check[0]&0xdf)==0x04 && (check[1]&8)!=0;
}
bool p4_rtc_set_calendar(const p4_rtc_bus_t *b, int64_t epoch) {
    uint8_t v[7];p4_rtc_registers_t check;
    if (!p4_rtc_encode(epoch,v) || !b->write(b->ctx,0,v,7) || !p4_rtc_read(b,&check) ||
        !check.calendar_valid || check.epoch_s < epoch || check.epoch_s > epoch+1) return false;
    /* Only a verified calendar write may clear OSF. Preserve alarm flags and EN32k. */
    uint8_t status=(check.status & 0x0c)|3;
    return b->write(b->ctx,15,&status,1) && b->read(b->ctx,15,&status,1) && !(status&0x80);
}
static void reset_alignment(p4_rtc_t *r) {
    memset(&r->alignment,0,sizeof(r->alignment));r->epoch_valid=false;
    r->reference_ns=r->reference_pps_ns=0;r->gps_report_ns=r->gps_pps_ns=0;
}
void p4_rtc_invalidate(p4_rtc_t *r) {
    reset_alignment(r);memset(&r->signal,0,sizeof(r->signal));
    r->edge_ns=r->raw_edge_ns=0;r->period_ns=0;r->fraction_ns=0;
}
void p4_rtc_update(p4_rtc_t *r, const p4_rtc_registers_t *v, bool ok, uint64_t now) {
    r->present=ok;
    if (!ok) { ++r->i2c_errors;r->calendar_valid=false;p4_rtc_invalidate(r);return; }
    r->osf=(v->status&0x80)!=0;r->aging=v->aging;r->temperature=v->temperature;
    r->calendar_valid=v->calendar_valid && !r->osf && !(v->control&0x80);
    r->calendar_s=v->epoch_s;r->calendar_ns=now;
    if (!r->calendar_valid || (v->control&0xdf)!=0x04 || !(v->status&8))p4_rtc_invalidate(r);
}
bool p4_rtc_qualified(const p4_rtc_t *r, uint64_t now) {
    return r->present && r->calendar_valid && !r->osf && r->epoch_valid &&
        r->alignment.qualified && r->signal.valid && r->reference_ns &&
        timing_edge_fresh(now,r->edge_ns,2500000000ULL) &&
        timing_edge_fresh(now,r->calendar_ns,2500000000ULL) && r->period_ns;
}
void p4_rtc_counter(p4_rtc_t *r,uint64_t ns,uint32_t sequence,uint64_t bound,
                   bool locked,uint64_t pps,int64_t epoch,uint32_t period,
                   uint32_t samples,uint64_t error) {
    bool continuous=!r->signal.last_ns || (ns>r->signal.last_ns &&
        sequence-r->signal.sequence==1 && ns-r->signal.last_ns>=995000000ULL &&
        ns-r->signal.last_ns<=1005000000ULL);
    if(continuous && r->signal.last_ns && r->signal.valid &&
       fabs((double)(ns-r->signal.last_ns)-r->signal.pico_period_ns)>100000.0)continuous=false;
    if(!continuous || !bound || bound>P4_RTC_CAPTURE_LIMIT_NS) {
        ++r->capture_faults;p4_rtc_invalidate(r);return;
    }
    r->raw_edge_ns=ns;r->capture_bound_ns=bound;
    bool reference=locked && samples>=60 && pps && pps!=r->gps_pps_ns && ns>=pps &&
        ns-pps<1500000000ULL && period>=995000000 && period<=1005000000 &&
        epoch>=946684800LL && epoch<4102444800LL;
    if(reference && r->gps_report_ns && ns>r->gps_report_ns && ns-r->gps_report_ns>=2500000000ULL) {
        /* Retain calibration through the outage, but require a fresh GPS
         * calibration after recovery instead of reusing an old rate model. */
        reset_alignment(r);r->signal.valid=false;r->signal.good_blocks=0;r->signal.base_ns=0;
    }
    rtc_32k_observe(&r->signal,ns,sequence,reference,period);
    if(!r->signal.valid)reset_alignment(r);
    if(r->epoch_valid)++r->epoch_s; /* Exactly one nominal RTC second per report. */
    r->sequence=sequence;r->edge_ns=ns;
    if(r->signal.pico_period_ns>0 && r->signal.pico_period_ns<=UINT32_MAX)
        r->period_ns=(uint32_t)llround(r->signal.pico_period_ns);
    if(!r->present || !r->calendar_valid || r->osf || !reference)return;
    int64_t utc=epoch*(int64_t)NS+(int64_t)llround((double)(ns-pps)*1e9/period);
    if(r->signal.valid) {
        uint32_t reports=sequence-r->gps_sequence;
        bool aligned=r->gps_report_ns && ns>r->gps_report_ns && ns-r->gps_report_ns<2500000000ULL &&
            reports>=1 && reports<=2;
        if(!aligned)reset_alignment(r);
        else {
            double elapsed=(double)reports*1e9/(1.0+r->signal.frequency_error_ppm/1e6);
            int64_t residual=utc-r->gps_report_utc_ns-(int64_t)llround(elapsed);
            if(llabs(residual)>1000000LL || !rtc_phase_observe(&r->alignment,residual))reset_alignment(r);
        }
        if(r->alignment.qualified) {
            r->epoch_s=utc/(int64_t)NS;r->fraction_ns=utc%(int64_t)NS;r->epoch_valid=true;
            r->reference_ns=ns;r->reference_s=epoch;r->reference_pps_ns=pps;
            r->reference_error_ns=error>UINT64_MAX-bound ? UINT64_MAX : error+bound;
        }
    }
    r->gps_report_ns=ns;r->gps_report_utc_ns=utc;r->gps_sequence=sequence;r->gps_pps_ns=pps;
}
