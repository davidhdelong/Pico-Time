#include "p4_regression.h"

#include <math.h>

typedef struct {
    double offset_ns, rate_ppb, sigma_ns, moment;
    unsigned runs;
} regression_t;

/* The newest edge is x=0. Subtract the nominal elapsed time before converting
 * to double so the fit operates on oscillator drift, even at long uptimes. */
static double edge_residual(const p4_regression_t *k, uint64_t edge, unsigned age) {
    unsigned i = (k->next + P4_REGRESSION_WINDOW - 1 - age) % P4_REGRESSION_WINDOW;
    return (double)((uint64_t)age * 1000000000ULL) - (double)(edge - k->edges[i]);
}

static regression_t fit_edges(const p4_regression_t *k, uint64_t edge) {
    unsigned count = k->count;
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

void p4_regression_reset(p4_regression_t *r) {
    r->count = r->next = 0;
    r->ready = false;
}

bool p4_regression_observe(p4_regression_t *r, uint64_t edge) {
    if (r->count) {
        uint64_t previous = r->edges[(r->next + P4_REGRESSION_WINDOW - 1) % P4_REGRESSION_WINDOW];
        if (edge <= previous || edge - previous < 995000000ULL || edge - previous > 1005000000ULL)
            p4_regression_reset(r);
    }
    r->edges[r->next] = edge;
    r->next = (r->next + 1) % P4_REGRESSION_WINDOW;
    if (r->count < P4_REGRESSION_WINDOW) ++r->count;
    if (r->count < P4_REGRESSION_MIN_EDGES) return false;

    regression_t model = fit_edges(r, edge);
    if (r->count >= 2 * P4_REGRESSION_MIN_EDGES && model.runs >= 2 && model.runs <= 4) {
        /* Correlated residuals suggest the rate has changed. Shorten the fit. */
        r->count /= 2;
        ++r->prunes;
        model = fit_edges(r, edge);
    }
    double period = 1e9 + model.rate_ppb;
    r->ready = period >= 995000000 && period <= 1005000000;
    if (!r->ready) return false;
    r->period_ns = (uint32_t)llround(period);
    r->rate_sigma_ppb = model.sigma_ns / sqrt(model.moment);
    r->residual_sigma_ns = model.sigma_ns;
    return true;
}
