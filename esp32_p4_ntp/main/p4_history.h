#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define P4_HISTORY_MINUTES 1440u
#define P4_HISTORY_PAGE 20u

typedef struct {
    uint32_t phase_resets, stability_resets, reference_changes, capture_faults;
} p4_history_events_t;

typedef struct {
    uint32_t minute, peak_phase_ns, max_message_age_ms;
    p4_history_events_t events;
    uint8_t samples, gps_samples, rtc_samples, phase_samples;
} p4_history_minute_t;

typedef struct {
    p4_history_minute_t minutes[P4_HISTORY_MINUTES];
    p4_history_events_t previous_events;
    uint32_t last_second;
    bool started;
} p4_history_t;

void p4_history_observe(p4_history_t *history, uint32_t second, bool gps, bool rtc,
    bool phase_valid, uint32_t phase_ns, uint32_t message_age_ms, p4_history_events_t events);
/* before is an exclusive minute cursor. Use UINT32_MAX for the newest page.
 * Returns the cursor for the older page, or zero when exhausted. */
uint32_t p4_history_page(const p4_history_t *history, uint32_t before,
    p4_history_minute_t page[P4_HISTORY_PAGE], size_t *count);
