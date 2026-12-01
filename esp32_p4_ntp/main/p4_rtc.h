#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include "../../rtc_holdover.h"
#include "../../rtc_32k.h"
/* Register transport is supplied by the bounded IDF I2C adapter, or a host fake. */
typedef struct {
    void *ctx;
    bool (*read)(void *, uint8_t, uint8_t *, size_t);
    bool (*write)(void *, uint8_t, const uint8_t *, size_t);
} p4_rtc_bus_t;
typedef struct {
    int64_t epoch_s;
    uint8_t control, status;
    int8_t aging;
    double temperature;
    bool calendar_valid;
} p4_rtc_registers_t;
#define P4_RTC_TRIM_TEST_WINDOW_S 21600u
typedef struct {
    rtc_frequency_filter_t fit;
    uint32_t bounds_ns[RTC_SLOPE_WINDOW];
    uint64_t origin_utc_ns, last_utc_ns, last_capture_ns;
    uint32_t origin_sequence, last_sequence;
    double capture_uncertainty_ppm;
} p4_rtc_trim_test_t;
typedef struct {
    uint32_t samples;
    uint64_t observed_s, fit_span_s;
    double frequency_ppm, uncertainty_ppm;
    bool estimate_valid, ready;
    int candidate_delta;
} p4_rtc_trim_status_t;
typedef struct {
    bool present, osf, calendar_valid, epoch_valid;
    bool aging_pending, aging_failed;
    int8_t aging;
    uint32_t aging_adjustments, aging_failures;
    double temperature;
    uint64_t calendar_ns, edge_ns, raw_edge_ns, reference_ns, reference_pps_ns;
    int64_t calendar_s, epoch_s, reference_s;
    int64_t fraction_ns, gps_report_utc_ns;
    uint64_t gps_report_ns, gps_pps_ns;
    uint32_t sequence, gps_sequence;
    uint32_t period_ns, i2c_errors, writes, write_errors, capture_faults;
    uint64_t capture_bound_ns, reference_error_ns;
    rtc_phase_filter_t alignment;
    rtc_32k_t signal;
    p4_rtc_trim_test_t trim_test;
} p4_rtc_t;
bool p4_rtc_decode(const uint8_t regs[7], int64_t *epoch);
bool p4_rtc_encode(int64_t epoch, uint8_t regs[7]);
bool p4_rtc_read(const p4_rtc_bus_t *bus, p4_rtc_registers_t *out);
bool p4_rtc_configure(const p4_rtc_bus_t *bus);
bool p4_rtc_set_calendar(const p4_rtc_bus_t *bus, int64_t epoch);
bool p4_rtc_write_aging(const p4_rtc_bus_t *bus, int8_t current, int8_t target);
/* Poll readiness or completion of a confirmed forced temperature conversion. */
bool p4_rtc_aging_conversion(const p4_rtc_bus_t *bus, int8_t target,
                           bool *requested, bool *complete);
void p4_rtc_invalidate(p4_rtc_t *r);
void p4_rtc_update(p4_rtc_t *r, const p4_rtc_registers_t *v, bool ok, uint64_t now);
/* One report per 32768 rising edges. The IRQ timestamp must have a validated
 * <=100 us latency bound; a fault discards calibration/epoch qualification. */
#define P4_RTC_CAPTURE_LIMIT_NS 100000ULL
/* Reconstruct the counter-reset edge from a bracketed post-reset count. The
 * broad 30..31 us cycle interval encloses the 995..1005 ms qualified local
 * 32768-cycle period with ample margin. IRQ delay is removed, not accepted as
 * timestamp error. Keep this arithmetic inline in the IRAM callback. */
static inline __attribute__((always_inline)) bool p4_rtc_capture_time(
    int count,uint64_t before,uint64_t after,uint64_t *edge,uint64_t *bound) {
    if(count<0 || count>=16384 || after<before)return false;
    uint32_t longest=(uint32_t)(count+1)*31000u;
    uint32_t shortest=(uint32_t)count*30000u;
    if(before<longest || after<shortest)return false;
    uint64_t lower=before-longest,upper=after-shortest;
    if(upper<lower)return false;
    uint64_t width=upper-lower;
    if(width>2*(P4_RTC_CAPTURE_LIMIT_NS-100))return false;
    uint64_t error=(width+1)/2+100; /* mapping/read tick allowance */
    if(error>P4_RTC_CAPTURE_LIMIT_NS)return false;
    *edge=lower+width/2;*bound=error;return true;
}
void p4_rtc_counter(p4_rtc_t *r, uint64_t ns, uint32_t sequence, uint64_t bound_ns,
    bool gps_locked, uint64_t pps_ns, int64_t pps_epoch,
    uint32_t pps_period_ns, uint32_t pps_samples, uint64_t error_ns);
bool p4_rtc_qualified(const p4_rtc_t *r, uint64_t now);
p4_rtc_trim_status_t p4_rtc_trim_status(const p4_rtc_t *r, bool gps_locked, uint64_t now);
bool p4_rtc_begin_aging(p4_rtc_t *r, bool gps_locked, uint64_t now, int8_t *target);
void p4_rtc_finish_aging(p4_rtc_t *r, bool applied);
