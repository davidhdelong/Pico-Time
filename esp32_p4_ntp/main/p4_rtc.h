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
typedef struct {
    bool present, osf, calendar_valid, polarity_known, polarity;
    uint8_t bad_phase;
    int8_t aging;
    double temperature;
    uint64_t calendar_ns, edge_ns, raw_edge_ns, reference_ns, reference_pps_ns;
    int64_t calendar_s, epoch_s, reference_s;
    uint32_t period_ns, i2c_errors, writes, write_errors, capture_faults;
    uint64_t capture_bound_ns, reference_error_ns;
    rtc_phase_filter_t phase;
    rtc_frequency_filter_t frequency;
    rtc_32k_t signal;
} p4_rtc_t;
bool p4_rtc_decode(const uint8_t regs[7], int64_t *epoch);
bool p4_rtc_encode(int64_t epoch, uint8_t regs[7]);
bool p4_rtc_read(const p4_rtc_bus_t *bus, p4_rtc_registers_t *out);
bool p4_rtc_configure(const p4_rtc_bus_t *bus);
bool p4_rtc_set_calendar(const p4_rtc_bus_t *bus, int64_t epoch);
void p4_rtc_invalidate(p4_rtc_t *r);
void p4_rtc_update(p4_rtc_t *r, const p4_rtc_registers_t *v, bool ok, uint64_t now);
void p4_rtc_edge(p4_rtc_t *r, uint64_t ns, bool high, bool gps_locked,
    uint64_t pps_ns, int64_t pps_epoch, uint32_t period_ns, uint32_t samples, uint64_t error_ns);
bool p4_rtc_qualified(const p4_rtc_t *r, uint64_t now);
