#include "p4_pps_loopback.h"

#include "board.h"
#include <inttypes.h>
#include "driver/gpio.h"
#include "driver/mcpwm_cap.h"
#include "esp_chip_info.h"
#include "esp_eth_mac_esp.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"

typedef struct {
    uint32_t ticks;
    uint32_t period;
    uint32_t count;
    int64_t received_us;
} capture_t;

static portMUX_TYPE lock = portMUX_INITIALIZER_UNLOCKED;
static capture_t gps, emac;
static uint32_t resolution_hz;
static bool active;
#if P4_PRECISION_PTP
static p4_pps_loopback_t discipline;
static bool (*reference_trusted)(void);
#endif

static bool capture_edge(mcpwm_cap_channel_handle_t channel,
                         const mcpwm_capture_event_data_t *event, void *context)
{
    (void)channel;
    capture_t *capture = context;
    int64_t received = esp_timer_get_time();
    portENTER_CRITICAL_ISR(&lock);
    capture->period = event->cap_value - capture->ticks;
    capture->ticks = event->cap_value;
    ++capture->count;
    capture->received_us = received;
    portEXIT_CRITICAL_ISR(&lock);
    return false;
}

void p4_pps_loopback_start(esp_eth_mac_t *mac)
{
    esp_chip_info_t chip;
    esp_chip_info(&chip);
    if (chip.revision < 300) return;

    mcpwm_cap_timer_handle_t timer = NULL;
    mcpwm_cap_channel_handle_t channels[2] = {NULL, NULL};
    const int pins[] = {P4_GPS_PPS, P4_GPSDO_GPIO};
    capture_t *const captures[] = {&gps, &emac};
    size_t enabled = 0;
    bool timer_enabled = false;
    bool output_enabled = false;
    mcpwm_capture_timer_config_t timer_config = {.group_id = 0,
        .clk_src = MCPWM_CAPTURE_CLK_SRC_DEFAULT};
    esp_err_t err = mcpwm_new_capture_timer(&timer_config, &timer);
    if (err != ESP_OK) goto fail;
    uint32_t hz;
    err = mcpwm_capture_timer_get_resolution(timer, &hz);
    if (err != ESP_OK) goto fail;
    const mcpwm_capture_event_callbacks_t callbacks = {.on_cap = capture_edge};
    for (size_t i = 0; i < 2; ++i) {
        mcpwm_capture_channel_config_t config = {.gpio_num = pins[i], .prescale = 1,
            .flags.pos_edge = true};
        err = mcpwm_new_capture_channel(timer, &config, &channels[i]);
        if (err != ESP_OK) goto fail;
        err = mcpwm_capture_channel_register_event_callbacks(channels[i], &callbacks, captures[i]);
        if (err != ESP_OK) goto fail;
        err = mcpwm_capture_channel_enable(channels[i]);
        if (err != ESP_OK) goto fail;
        ++enabled;
    }
    /* The output-direction API resets the matrix output selector. Enable
     * the pad first, then route EMAC and leave the selector untouched. */
    err = gpio_set_direction(P4_GPSDO_GPIO, GPIO_MODE_INPUT_OUTPUT);
    if (err != ESP_OK) goto fail;
    output_enabled = true;
    err = esp_eth_mac_set_pps_out_freq(mac, 0);
    if (err != ESP_OK) goto fail;
    err = esp_eth_mac_set_pps_out_gpio(mac, P4_GPSDO_GPIO);
    if (err != ESP_OK) goto fail;
    err = gpio_input_enable(P4_GPSDO_GPIO);
    if (err != ESP_OK) goto fail;
    err = mcpwm_capture_timer_enable(timer);
    if (err != ESP_OK) goto fail;
    timer_enabled = true;
    err = mcpwm_capture_timer_start(timer);
    if (err != ESP_OK) goto fail;

    portENTER_CRITICAL(&lock);
    resolution_hz = hz;
    active = true;
    portEXIT_CRITICAL(&lock);
    ESP_LOGI("pps_loopback", "EMAC PPS same-pad capture on GPIO%d at %" PRIu32 " Hz",
             P4_GPSDO_GPIO, hz);
    return;

fail:
    if (timer_enabled) (void)mcpwm_capture_timer_disable(timer);
    while (enabled) (void)mcpwm_capture_channel_disable(channels[--enabled]);
    for (size_t i = 0; i < 2; ++i) {
        if (channels[i]) (void)mcpwm_del_capture_channel(channels[i]);
    }
    if (timer) (void)mcpwm_del_capture_timer(timer);
    if (output_enabled) (void)gpio_output_disable(P4_GPSDO_GPIO);
    ESP_LOGW("pps_loopback", "Test capture unavailable: %s", esp_err_to_name(err));
}

static bool recent_regular(capture_t sample, uint32_t hz, int64_t now)
{
    uint32_t tolerance = hz / 100;
    return sample.count >= 2 && now - sample.received_us < 1500000 &&
           sample.period >= hz - tolerance && sample.period <= hz + tolerance;
}

p4_pps_loopback_t p4_pps_loopback_snapshot(void)
{
    portENTER_CRITICAL(&lock);
    capture_t g = gps, e = emac;
    p4_pps_loopback_t result = {.active = active, .resolution_hz = resolution_hz,
        .gps_edges = g.count, .emac_edges = e.count};
#if P4_PRECISION_PTP
    result.applied_ppb = discipline.applied_ppb;
    result.adjustments = discipline.adjustments;
    result.adjustment_errors = discipline.adjustment_errors;
    result.startup_aligned = discipline.startup_aligned;
    result.steering = discipline.steering;
#endif
    portEXIT_CRITICAL(&lock);
    uint32_t hz = result.resolution_hz;
    int64_t now = esp_timer_get_time();
    if (hz && recent_regular(g, hz, now) && recent_regular(e, hz, now)) {
        /* This measures modulo-one-second phase only. Hardware tick values
         * determine phase; callback arrival is used solely for freshness. */
        int64_t ticks = (int32_t)(e.ticks - g.ticks);
        /* If only one channel has seen the next edge, use its preceding
         * edge. Use the measured period to avoid folding in timer drift. */
        if (ticks > (int64_t)e.period / 2) ticks -= e.period;
        else if (ticks < -(int64_t)g.period / 2) ticks += g.period;
        result.rate_error_ppb = (int32_t)(((int64_t)e.period - g.period) * 1000000000LL / g.period);
        result.gps_capture_age_us = (uint32_t)(now - g.received_us);
        result.phase_valid = true;
        result.phase_ns = ticks * 1000000000LL / hz;
    }
    return result;
}

#if P4_PRECISION_PTP
#define FREQ_LIMIT_PPB 100000
#define SLEW_LIMIT_PPB 400
#define MAX_TRACK_PHASE_NS 5000000

static int32_t limit(int64_t value, int32_t bound)
{
    return value > bound ? bound : value < -bound ? -bound : (int32_t)value;
}

static bool set_rate(esp_eth_mac_t *mac, int32_t ppb)
{
    /* Absolute from the base addend. The similarly named freq_ppb API
     * applies a relative change and would compound the PI output. */
    esp_err_t err = esp_eth_mac_adj_ptp_time(mac, ppb);
    portENTER_CRITICAL(&lock);
    if (err == ESP_OK) {
        discipline.applied_ppb = ppb;
        ++discipline.adjustments;
    } else {
        ++discipline.adjustment_errors;
    }
    portEXIT_CRITICAL(&lock);
    return err == ESP_OK;
}

static void steer_task(void *arg)
{
    esp_eth_mac_t *mac = arg;
    uint32_t last_gps = 0, last_emac = 0;
    int64_t integral = 0;
    bool tracking = false;
    for (;;) {
        vTaskDelay(pdMS_TO_TICKS(50));
        p4_pps_loopback_t sample = p4_pps_loopback_snapshot();
        if (!sample.phase_valid || !reference_trusted()) {
            tracking = false;
            portENTER_CRITICAL(&lock);
            discipline.steering = false;
            portEXIT_CRITICAL(&lock);
            continue;
        }
        if (sample.gps_edges == last_gps || sample.emac_edges == last_emac) continue;
        bool continuous = sample.gps_edges - last_gps == 1 && sample.emac_edges - last_emac == 1;
        last_gps = sample.gps_edges;
        last_emac = sample.emac_edges;
        if (!continuous) tracking = false;
        if (!tracking) integral = 0;

        const int64_t phase = sample.phase_ns;
        const int32_t old = sample.applied_ppb;
        int32_t next;
        if (phase > MAX_TRACK_PHASE_NS || phase < -MAX_TRACK_PHASE_NS) {
            /* A missed cold-start phase step may require long acquisition.
             * Use continuous frequency-only motion even for large errors. */
            next = phase > 0 ? FREQ_LIMIT_PPB : -FREQ_LIMIT_PPB;
            tracking = false;
        } else {
            /* Position form with a retained rate at acquisition. Work in
             * integer ns/ppb with fractional integral accumulation. */
            if (!tracking) integral = (int64_t)old * 1000;
            int64_t candidate = integral + phase * 8;
            int64_t requested = (candidate + phase * 150) / 1000;
            next = limit(requested, FREQ_LIMIT_PPB);
            if (requested == next && requested - old <= SLEW_LIMIT_PPB &&
                requested - old >= -SLEW_LIMIT_PPB) integral = candidate;
            tracking = true;
        }
        next = old + limit((int64_t)next - old, SLEW_LIMIT_PPB);
        bool applied = next == old || set_rate(mac, next);
        portENTER_CRITICAL(&lock);
        discipline.steering = applied;
        portEXIT_CRITICAL(&lock);
    }
}

void p4_pps_steer_start(esp_eth_mac_t *mac, bool (*trusted)(void))
{
    if (!p4_pps_loopback_snapshot().active) return;
    reference_trusted = trusted;
    /* The MAC epoch is arbitrary: only its fractional phase is aligned.
     * The packet timestamp maps continue to supply UTC and TAI epochs. */
    int64_t deadline = esp_timer_get_time() + 7000000;
    do {
        p4_pps_loopback_t sample = p4_pps_loopback_snapshot();
        if (sample.phase_valid && trusted()) {
            (void)set_rate(mac, limit(sample.rate_error_ppb, FREQ_LIMIT_PPB));
            eth_mac_time_t time;
            if (esp_eth_mac_get_ptp_time(mac, &time) == ESP_OK) {
                int64_t target = (int64_t)time.seconds * 1000000000LL +
                                 time.nanoseconds + sample.phase_ns;
                if (target > 0) {
                    time.seconds = (uint32_t)(target / 1000000000LL);
                    time.nanoseconds = (uint32_t)(target % 1000000000LL);
                    esp_err_t err = esp_eth_mac_set_ptp_time(mac, &time);
                    portENTER_CRITICAL(&lock);
                    discipline.startup_aligned = err == ESP_OK;
                    if (err != ESP_OK) ++discipline.adjustment_errors;
                    portEXIT_CRITICAL(&lock);
                }
            }
            break;
        }
        vTaskDelay(pdMS_TO_TICKS(50));
    } while (esp_timer_get_time() < deadline);
    if (xTaskCreate(steer_task, "emac-steer", 3072, mac, 7, NULL) != pdPASS)
        ESP_LOGW("pps_loopback", "Could not start EMAC steering task");
}
#endif
