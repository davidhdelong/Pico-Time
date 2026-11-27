#include "p4_history.h"

_Static_assert(sizeof(p4_history_minute_t) == 32, "History must fit its RAM budget");

void p4_history_observe(p4_history_t *history, uint32_t second, bool gps, bool rtc,
    bool phase_valid, uint32_t phase_ns, uint32_t message_age_ms, p4_history_events_t events) {
    if (history->started && second <= history->last_second) return;
    uint32_t minute = second / 60;
    p4_history_minute_t *row = &history->minutes[minute % P4_HISTORY_MINUTES];
    if (row->minute != minute)
        *row = (p4_history_minute_t){.minute = minute};
    ++row->samples;
    if (gps) ++row->gps_samples;
    if (!gps && rtc) ++row->rtc_samples;
    if (phase_valid) {
        ++row->phase_samples;
        if (phase_ns > row->peak_phase_ns) row->peak_phase_ns = phase_ns;
    }
    if (message_age_ms > row->max_message_age_ms)
        row->max_message_age_ms = message_age_ms;
    row->events.phase_resets += events.phase_resets - history->previous_events.phase_resets;
    row->events.stability_resets += events.stability_resets - history->previous_events.stability_resets;
    row->events.reference_changes += events.reference_changes - history->previous_events.reference_changes;
    row->events.capture_faults += events.capture_faults - history->previous_events.capture_faults;
    history->previous_events = events;
    history->last_second = second;
    history->started = true;
}

uint32_t p4_history_page(const p4_history_t *history, uint32_t before,
    p4_history_minute_t page[P4_HISTORY_PAGE], size_t *count) {
    *count = 0;
    if (!history->started) return 0;
    uint32_t end = history->last_second / 60 + 1;
    uint32_t oldest = end > P4_HISTORY_MINUTES ? end - P4_HISTORY_MINUTES : 0;
    if (before < end) end = before;
    for (unsigned i = 0; i < P4_HISTORY_PAGE && end > oldest; ++i) {
        --end;
        const p4_history_minute_t *row = &history->minutes[end % P4_HISTORY_MINUTES];
        if (row->samples && row->minute == end)
            page[(*count)++] = *row;
    }
    return end > oldest ? end : 0;
}
