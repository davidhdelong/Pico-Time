#include "p4_kalman.h"

#include <math.h>
#include <string.h>

const unsigned p4_kalman_horizon_s[P4_KALMAN_HORIZONS] = {1, 30, 300};

static double difference(uint64_t a, uint64_t b) {
    return a >= b ? (double)(a - b) : -(double)(b - a);
}

void p4_kalman_gap(p4_kalman_t *k) {
    if (!k->last_edge_ns) return;
    ++k->resets;
    k->last_edge_ns = 0;
    k->warmup = 0;
    memset(k->forecast, 0, sizeof(k->forecast));
}

static void score(p4_kalman_score_t *s, double pll, double kalman) {
    ++s->samples;
    s->pll_squared_ns += pll * pll;
    s->kalman_squared_ns += kalman * kalman;
    s->pll_peak_ns = fmax(s->pll_peak_ns, fabs(pll));
    s->kalman_peak_ns = fmax(s->kalman_peak_ns, fabs(kalman));
}

void p4_kalman_observe(p4_kalman_t *k, uint64_t edge, uint64_t pll_anchor,
                       uint32_t pll_period, bool qualified) {
    if (!qualified) {
        p4_kalman_gap(k);
        return;
    }
    uint64_t elapsed = edge - k->last_edge_ns;
    if (elapsed < 995000000ULL || elapsed > 1005000000ULL) p4_kalman_gap(k);
    if (!k->last_edge_ns) {
        k->last_edge_ns = edge;
        k->offset_ns = 0;
        k->period_ns = pll_period;
        k->p00 = 10000;
        k->p01 = 0;
        k->p11 = 10000;
    } else {
        /* Two states: phase relative to the latest edge and the local counter
         * period. Predict before assimilating the next edge at a 1 s cadence. */
        double innovation = (double)elapsed - (k->offset_ns + k->period_ns);
        if (k->warmup >= 60) {
            score(&k->score[0], (double)elapsed - k->pll_next_ns, innovation);
        }
        if (fabs(innovation) > 2000) {
            ++k->rejected;
            p4_kalman_gap(k);
            return;
        }
        /* Initial noise model in ns²: 100 ns PPS measurement sigma, 2 ns
         * phase and 2 ns/s rate process sigmas per second. */
        const double measurement_variance = 10000;
        double a = k->p00 + 2 * k->p01 + k->p11 + 4;
        double b = k->p01 + k->p11;
        double c = k->p11 + 4;
        double inv = 1 / (a + measurement_variance);
        double phase_gain = a * inv, period_gain = b * inv;
        k->offset_ns = -(1 - phase_gain) * innovation;
        k->period_ns += period_gain * innovation;
        k->p00 = (1 - phase_gain) * a;
        k->p01 = (1 - phase_gain) * b;
        k->p11 = c - period_gain * b;
        k->last_edge_ns = edge;
        if (k->warmup < 60) ++k->warmup;
    }
    k->pll_next_ns = difference(pll_anchor, edge) + pll_period;
    /* A single frozen origin per horizon. Neither predictor can train on
     * intervening edges for these open-loop comparisons. */
    if (k->warmup >= 60) {
        p4_kalman_forecast_t origin = {.edge_ns = edge,
            .pll_offset_ns = difference(pll_anchor, edge), .pll_period_ns = pll_period,
            .kalman_offset_ns = k->offset_ns, .kalman_period_ns = k->period_ns};
        for (unsigned i = 0; i < P4_KALMAN_HORIZONS - 1; ++i) {
            p4_kalman_forecast_t *f = &k->forecast[i];
            unsigned horizon = p4_kalman_horizon_s[i + 1];
            if (f->edge_ns && ++f->age_s == horizon) {
                double measured = difference(edge, f->edge_ns);
                score(&k->score[i + 1], measured - f->pll_offset_ns - horizon * f->pll_period_ns,
                      measured - f->kalman_offset_ns - horizon * f->kalman_period_ns);
                f->edge_ns = 0;
            }
            if (!f->edge_ns) *f = origin;
        }
    }
}
