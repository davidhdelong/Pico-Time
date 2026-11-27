#pragma once
#include <stdbool.h>
#include <stdint.h>

/* Startup-only cross calibration. The two counters use the same clock/divider;
 * no runtime origin changes are allowed after timestamps have been published. */
typedef struct { uint64_t origin_ns, bound_ns; unsigned samples; } p4_capture_alignment_t;
static inline bool p4_capture_align(p4_capture_alignment_t *a, uint64_t before,
                                   uint64_t read, uint64_t after, uint64_t tick) {
    if (!tick || after < before || read > before || after-before > 1000 ||
        after > UINT64_MAX/tick) return false;
    uint64_t ticks=(after-before+1)/2+2;
    if(ticks>UINT64_MAX/tick)return false;
    uint64_t bound=ticks*tick;
    ++a->samples;
    if (!a->bound_ns || bound<a->bound_ns) {
        a->origin_ns=(before+(after-before)/2-read)*tick;
        a->bound_ns=bound;
    }
    return true;
}
