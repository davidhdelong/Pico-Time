#include "p4_history.h"
#include <assert.h>
#include <stdio.h>

int main(void) {
    static p4_history_t history;
    p4_history_minute_t rows[P4_HISTORY_PAGE];
    size_t count;
    assert(p4_history_page(&history, UINT32_MAX, rows, &count) == 0 && count == 0);

    p4_history_observe(&history, 0, true, true, true, 50, 70, (p4_history_events_t){0});
    p4_history_observe(&history, 2, true, false, true, 70, 50, (p4_history_events_t){0});
    p4_history_observe(&history, 2, false, false, true, 500, 500, (p4_history_events_t){0});
    p4_history_observe(&history, 3, false, true, false, 500, 100, (p4_history_events_t){1, 2, 3, 4});
    assert(p4_history_page(&history, UINT32_MAX, rows, &count) == 0 && count == 1);
    assert(rows[0].minute == 0 && rows[0].samples == 3);
    assert(rows[0].gps_samples == 2 && rows[0].rtc_samples == 1 && rows[0].phase_samples == 2);
    assert(rows[0].peak_phase_ns == 70 && rows[0].max_message_age_ms == 100);
    assert(rows[0].events.phase_resets == 1 && rows[0].events.stability_resets == 2);
    assert(rows[0].events.reference_changes == 3 && rows[0].events.capture_faults == 4);

    /* Fill more than a day and confirm every page has a stable exclusive cursor. */
    for (uint32_t second = 4; second < 1441u * 60; ++second) {
        p4_history_observe(&history, second, true, false, true, 23, 500,
            (p4_history_events_t){second + 1, 2, 3, 4});
    }
    uint32_t before = UINT32_MAX;
    unsigned expected = 1440;
    do {
        before = p4_history_page(&history, before, rows, &count);
        assert(count == P4_HISTORY_PAGE);
        for (size_t i = 0; i < count; ++i) {
            assert(rows[i].minute == expected-- && rows[i].samples == 60);
            assert(rows[i].events.phase_resets == 60 && rows[i].events.stability_resets == 0);
        }
    } while (before);
    assert(expected == 0);
    assert(p4_history_page(&history, 1, rows, &count) == 0 && count == 0);

    /* A skipped minute is a gap. A large jump must not revive stale slots. */
    p4_history_observe(&history, 2881u * 60, false, false, false, 0, UINT32_MAX,
        (p4_history_events_t){86460, 2, 3, 4});
    assert(p4_history_page(&history, UINT32_MAX, rows, &count) == 2862 && count == 1);
    assert(rows[0].minute == 2881 && rows[0].max_message_age_ms == UINT32_MAX);
    puts("P4 history sampling, event deltas, 24-hour rollover, gaps and pagination passed");
}
