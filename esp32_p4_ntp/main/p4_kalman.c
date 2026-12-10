#include "p4_kalman.h"

#include <math.h>
#include <string.h>

const unsigned p4_kalman_horizon_s[P4_KALMAN_HORIZONS] = {1, 30, 60, 300};
static const double nominal_period = 1e9;

static double difference(uint64_t a, uint64_t b) {
    return a >= b ? (double)(a - b) : -(double)(b - a);
}

static void reset_predictors(p4_kalman_t *k) {
    if (!k->last_edge_ns) return;
    ++k->resets;
    k->last_edge_ns = 0;
    k->warmup = 0;
    k->regression_count = k->regression_next = 0;
    memset(k->forecast, 0, sizeof(k->forecast));
}

void p4_kalman_gap(p4_kalman_t *k) {
    if (k->dropout.state == P4_DROPOUT_RUNNING)
        k->dropout.state = P4_DROPOUT_REFERENCE_LOST;
    reset_predictors(k);
}

bool p4_dropout_start(p4_kalman_t *k, uint64_t now, unsigned duration) {
    const p4_kalman_forecast_t *origin = &k->forecast[0];
    if ((duration != 30 && duration != 60 && duration != 300) ||
        k->dropout.state == P4_DROPOUT_RUNNING || !origin->edge_ns ||
        now < origin->edge_ns || now - origin->edge_ns > 1500000000ULL) return false;
    k->dropout = (p4_dropout_test_t){.state = P4_DROPOUT_RUNNING, .duration_s = duration,
        .last_reference_ns = origin->edge_ns, .origin = *origin};
    return true;
}

bool p4_dropout_cancel(p4_kalman_t *k) {
    if (k->dropout.state != P4_DROPOUT_RUNNING) return false;
    k->dropout.state = P4_DROPOUT_CANCELLED;
    return true;
}

typedef struct {
    double offset_ns, rate_ppb, sigma_ns, moment;
    unsigned runs;
} regression_t;

/* The newest edge is x=0. Subtract the nominal elapsed time before converting
 * to double so the fit operates on oscillator drift, even at long uptimes. */
static double edge_residual(const p4_kalman_t *k, uint64_t edge, unsigned age) {
    unsigned i = (k->regression_next + P4_REGRESSION_WINDOW - 1 - age) % P4_REGRESSION_WINDOW;
    return (double)((uint64_t)age * 1000000000ULL) - (double)(edge - k->regression_edges[i]);
}

static regression_t fit(const p4_kalman_t *k, uint64_t edge) {
    unsigned count = k->regression_count;
    double mean_age = (count - 1) / 2.0;
    double sum = 0, covariance = 0;
    for (unsigned age = 0; age < count; ++age) {
        double y = edge_residual(k, edge, age);
        sum += y;
        covariance += (mean_age - age) * y;
    }
    regression_t fit = {.moment = (double)count * (count * count - 1) / 12.0};
    fit.rate_ppb = covariance / fit.moment;
    fit.offset_ns = sum / count + fit.rate_ppb * mean_age;
    double squared = 0;
    int previous_sign = 0;
    for (unsigned age = 0; age < count; ++age) {
        double residual = edge_residual(k, edge, age) - (fit.offset_ns - fit.rate_ppb * age);
        squared += residual * residual;
        /* Ignore residuals below one capture tick in the runs check. */
        int sign = (residual > 100) - (residual < -100);
        if (!sign) continue;
        if (sign != previous_sign) ++fit.runs;
        previous_sign = sign;
    }
    fit.sigma_ns = fmax(100, sqrt(squared / (count - 2)));
    return fit;
}

static p4_forecast_errors_t score(p4_kalman_score_t *s, const p4_kalman_forecast_t *f,
                                  unsigned horizon, uint64_t edge) {
    double elapsed = difference(edge, f->edge_ns);
    double pll = elapsed - f->pll_offset_ns - horizon * f->pll_period_ns;
    double kalman = elapsed - f->kalman_offset_ns - horizon * f->kalman_period_ns;
    double regression = elapsed - f->regression_offset_ns - horizon * f->regression_period_ns;
    double count = f->regression_samples;
    double distance = horizon + (count - 1) / 2.0;
    double moment = count * (count * count - 1) / 12.0;
    /* Nominal 3-sigma prediction interval, including the measured PPS. */
    double bound = 3 * f->regression_sigma_ns * sqrt(1 + 1 / count + distance * distance / moment);
    ++s->samples;
    s->pll_squared_ns += pll * pll;
    s->kalman_squared_ns += kalman * kalman;
    s->pll_peak_ns = fmax(s->pll_peak_ns, fabs(pll));
    s->kalman_peak_ns = fmax(s->kalman_peak_ns, fabs(kalman));
    s->regression_squared_ns += regression * regression;
    s->regression_peak_ns = fmax(s->regression_peak_ns, fabs(regression));
    s->regression_bound_sum_ns += bound;
    s->regression_covered += fabs(regression) <= bound;
    return (p4_forecast_errors_t){pll, kalman, regression, bound};
}

static bool consecutive(uint64_t edge, uint64_t previous) {
    return edge >= previous && edge - previous >= 995000000ULL && edge - previous <= 1005000000ULL;
}

static void dropout_observe(p4_dropout_test_t *test, uint64_t edge) {
    if (test->state != P4_DROPOUT_RUNNING) return;
    if (!consecutive(edge, test->last_reference_ns)) {
        test->state = P4_DROPOUT_REFERENCE_LOST;
        return;
    }
    test->last_reference_ns = edge;
    test->latest = score(&test->score, &test->origin, (unsigned)test->score.samples + 1, edge);
    if (test->score.samples == test->duration_s) test->state = P4_DROPOUT_COMPLETE;
}

void p4_kalman_observe(p4_kalman_t *k, uint64_t edge, uint64_t pll_anchor,
                       uint32_t pll_period, bool qualified) {
    if (!qualified) {
        p4_kalman_gap(k);
        return;
    }
    dropout_observe(&k->dropout, edge);
    uint64_t elapsed = edge - k->last_edge_ns;
    if (!consecutive(edge, k->last_edge_ns)) reset_predictors(k);
    for (unsigned i = 0; i < P4_KALMAN_HORIZONS; ++i) {
        p4_kalman_forecast_t *f = &k->forecast[i];
        unsigned horizon = p4_kalman_horizon_s[i];
        if (f->edge_ns && ++f->age_s == horizon) {
            score(&k->score[i], f, horizon, edge);
            f->edge_ns = 0;
        }
    }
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
        if (fabs(innovation) > 2000) {
            ++k->rejected;
            reset_predictors(k);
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
        if (k->warmup < P4_KALMAN_WARMUP) ++k->warmup;
    }
    k->regression_edges[k->regression_next] = edge;
    k->regression_next = (k->regression_next + 1) % P4_REGRESSION_WINDOW;
    if (k->regression_count < P4_REGRESSION_WINDOW) ++k->regression_count;
    if (k->warmup < P4_KALMAN_WARMUP) return;

    regression_t model = fit(k, edge);
    if (k->regression_count >= 32 && model.runs >= 2 && model.runs <= 4) {
        /* Clustered signed residuals suggest a frequency change. Drop the
         * oldest half while retaining at least 16 qualified observations. */
        k->regression_count /= 2;
        ++k->regression_prunes;
        model = fit(k, edge);
    }
    k->regression_rate_ppb = model.rate_ppb;
    k->regression_rate_sigma_ppb = model.sigma_ns / sqrt(model.moment);
    /* Freeze all three models at the same qualified edge for each horizon.
     * Later PPS observations score the forecast without changing it. */
    for (unsigned i = 0; i < P4_KALMAN_HORIZONS; ++i) {
        p4_kalman_forecast_t *f = &k->forecast[i];
        if (!f->edge_ns) {
            *f = (p4_kalman_forecast_t){.edge_ns = edge,
                .pll_offset_ns = difference(pll_anchor, edge), .pll_period_ns = pll_period,
                .kalman_offset_ns = k->offset_ns, .kalman_period_ns = k->period_ns,
                .regression_offset_ns = model.offset_ns,
                .regression_period_ns = nominal_period + model.rate_ppb,
                .regression_sigma_ns = model.sigma_ns,
                .regression_samples = k->regression_count};
        }
    }
}
