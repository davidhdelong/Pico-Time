#include "p4_gpsdo.h"
#include "p4_gpsdo_rate.h"
#include "board.h"
#include "driver/gpio.h"
#include "driver/i2s_std.h"
#include "esp_timer.h"
#include "esp_rom_crc.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "nvs.h"
#include <stdbool.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define GPSDO_HOLDOVER_US (300ULL * 1000000)
#define GPSDO_TUNE_INTERVAL_US (30ULL * 1000000)

static SemaphoreHandle_t lock;
static uint32_t requested_hz, driver_hz;
static const char *output_state = "disabled";
static uint32_t (*read_period)(void);
extern const char gpsdo_html[] asm("_binary_gpsdo_html_start");

/* Independent AT24C32 pages, following the GNSS configuration pages. */
static const uint16_t eeprom_addresses[] = {0x0e40, 0x0e60};
static i2c_master_dev_handle_t eeprom;
static SemaphoreHandle_t eeprom_mutex;
static unsigned saved_slot;
static uint32_t saved_sequence;

typedef struct {
    uint32_t magic;
    uint32_t sequence;
    uint32_t hz;
    uint32_t crc;
} gpsdo_record_t;

#define GPSDO_RECORD_MAGIC UINT32_C(0x314f4447)

static bool read_record(unsigned slot, gpsdo_record_t *record) {
    uint16_t address = eeprom_addresses[slot];
    uint8_t pointer[] = {address >> 8, address};
    return i2c_master_transmit_receive(eeprom, pointer, sizeof(pointer),
                                       (uint8_t *)record, sizeof(*record), 30) == ESP_OK;
}

static uint32_t record_crc(const gpsdo_record_t *record) {
    return esp_rom_crc32_le(0, (const uint8_t *)record, offsetof(gpsdo_record_t, crc));
}

static bool persist_frequency(uint32_t hz) {
    if (!eeprom) return false;
    unsigned slot = saved_slot ^ 1;
    uint32_t sequence = saved_sequence + 1;
    gpsdo_record_t record = {
        .magic = GPSDO_RECORD_MAGIC, .sequence = sequence ? sequence : 1, .hz = hz,
    };
    record.crc = record_crc(&record);
    uint16_t address = eeprom_addresses[slot];
    uint8_t packet[2 + sizeof(record)] = {address >> 8, address};
    memcpy(packet + 2, &record, sizeof(record));

    xSemaphoreTake(eeprom_mutex, portMAX_DELAY);
    bool verified = false;
    if (i2c_master_transmit(eeprom, packet, sizeof(packet), 30) == ESP_OK) {
        vTaskDelay(pdMS_TO_TICKS(12) + 1);
        gpsdo_record_t actual;
        verified = read_record(slot, &actual) && !memcmp(&record, &actual, sizeof(record));
    }
    xSemaphoreGive(eeprom_mutex);
    if (verified) {
        saved_slot = slot;
        saved_sequence = record.sequence;
    }
    return verified;
}

static void load_frequency(void) {
    if (!eeprom) return;
    for (unsigned slot = 0; slot < 2; ++slot) {
        gpsdo_record_t record;
        if (read_record(slot, &record) && record.magic == GPSDO_RECORD_MAGIC &&
            record.crc == record_crc(&record) && p4_gpsdo_frequency_valid(record.hz) &&
            record.sequence && (!saved_sequence || (int32_t)(record.sequence - saved_sequence) > 0)) {
            saved_sequence = record.sequence;
            saved_slot = slot;
            requested_hz = record.hz;
        }
    }
    if (saved_sequence) return;

    /* Import settings saved by firmware that used flash. EEPROM wins once verified. */
    nvs_handle_t nvs;
    if (nvs_open("p4_gpsdo", NVS_READONLY, &nvs) == ESP_OK) {
        uint32_t legacy_hz;
        if (nvs_get_u32(nvs, "frequency_hz", &legacy_hz) == ESP_OK &&
            p4_gpsdo_frequency_valid(legacy_hz) && persist_frequency(legacy_hz))
            requested_hz = legacy_hz;
        nvs_close(nvs);
    }
}

static void publish(const char *state, uint32_t hz) {
    xSemaphoreTake(lock, portMAX_DELAY);
    output_state = state;
    driver_hz = hz;
    xSemaphoreGive(lock);
}

static void stop(i2s_chan_handle_t *channel) {
    if (*channel) {
        (void)i2s_channel_disable(*channel);
        (void)i2s_del_channel(*channel);
        *channel = NULL;
        (void)gpio_reset_pin(P4_GPSDO_GPIO);
    }
}

static bool tune(i2s_chan_handle_t channel, uint32_t target, uint32_t *actual) {
    const i2s_tuning_config_t settings = {
        .tune_mode = I2S_TUNING_MODE_SET,
        .tune_mclk_val = (int32_t)target,
        .min_delta_mclk = -125000,
        .max_delta_mclk = 125000,
    };
    i2s_tuning_info_t info;
    if (i2s_channel_tune_rate(channel, &settings, &info) != ESP_OK || info.curr_mclk_hz <= 0)
        return false;
    *actual = (uint32_t)info.curr_mclk_hz;
    return true;
}

static bool start(i2s_chan_handle_t *channel, uint32_t target, uint32_t *actual) {
    i2s_chan_config_t allocation = I2S_CHANNEL_DEFAULT_CONFIG(I2S_NUM_AUTO, I2S_ROLE_MASTER);
    allocation.dma_desc_num = 2;
    allocation.dma_frame_num = 960;
    allocation.auto_clear_after_cb = true;
    i2s_std_config_t standard = {
        .clk_cfg = I2S_STD_CLK_DEFAULT_CONFIG((target + 128)/256),
        .slot_cfg = I2S_STD_PHILIPS_SLOT_DEFAULT_CONFIG(I2S_DATA_BIT_WIDTH_16BIT, I2S_SLOT_MODE_STEREO),
        .gpio_cfg = {.mclk = P4_GPSDO_GPIO, .bclk = I2S_GPIO_UNUSED, .ws = I2S_GPIO_UNUSED,
                     .dout = I2S_GPIO_UNUSED, .din = I2S_GPIO_UNUSED},
    };
    standard.clk_cfg.clk_src = I2S_CLK_SRC_APLL;
    standard.clk_cfg.mclk_multiple = I2S_MCLK_MULTIPLE_256;
    if (i2s_new_channel(&allocation, channel, NULL) != ESP_OK) return false;
    if (i2s_channel_init_std_mode(*channel, &standard) == ESP_OK &&
        tune(*channel, target, actual) && i2s_channel_enable(*channel) == ESP_OK)
        return true;
    stop(channel);
    return false;
}

static void worker(void *unused) {
    (void)unused;
    i2s_chan_handle_t channel = NULL;
    uint32_t previous = 0, last_target = 0, actual = 0;
    uint64_t last_lock = 0, last_tune = 0;
    for (;;) {
        xSemaphoreTake(lock, portMAX_DELAY);
        uint32_t hz = requested_hz;
        xSemaphoreGive(lock);
        uint64_t now = esp_timer_get_time();
        uint32_t target = hz ? p4_gpsdo_target_hz(hz, read_period()) : 0;
        if (hz != previous) {
            stop(&channel);
            previous = hz;
            last_lock = last_tune = last_target = actual = 0;
        }
        if (!hz) publish("disabled", 0);
        else if (!target) {
            if (channel && now - last_lock < GPSDO_HOLDOVER_US) publish("holdover", actual);
            else {
                stop(&channel);
                publish("waiting for GPS", 0);
            }
        } else {
            last_lock = now;
            bool failed = false;
            uint32_t difference = target > last_target ? target - last_target : last_target - target;
            if ((!channel || (uint64_t)difference * 500000 >= hz) &&
                (!last_tune || now - last_tune >= GPSDO_TUNE_INTERVAL_US)) {
                last_tune = now;
                bool ok = channel ? tune(channel, target, &actual) : start(&channel, target, &actual);
                if (ok) last_target = target;
                else {
                    stop(&channel);
                    failed = true;
                }
            }
            publish(channel ? "GPS tracking" : failed || last_tune ? "output fault" : "waiting for GPS",
                    channel ? actual : 0);
        }
        vTaskDelay(pdMS_TO_TICKS(1000));
    }
}

static esp_err_t page(httpd_req_t *request) {
    return httpd_resp_sendstr(request, gpsdo_html);
}

static esp_err_t get(httpd_req_t *request) {
    char json[160];
    xSemaphoreTake(lock, portMAX_DELAY);
    snprintf(json, sizeof(json), "{\"gpio\":%d,\"frequency_hz\":%u,\"driver_hz\":%u,\"state\":\"%s\"}",
             P4_GPSDO_GPIO, (unsigned)requested_hz, (unsigned)driver_hz, output_state);
    xSemaphoreGive(lock);
    httpd_resp_set_type(request, "application/json");
    return httpd_resp_sendstr(request, json);
}

static esp_err_t save(httpd_req_t *request) {
    char content_type[32];
    if (httpd_req_get_hdr_value_str(request, "Content-Type", content_type,
                                    sizeof(content_type)) != ESP_OK ||
        strcmp(content_type, "application/json")) {
        httpd_resp_set_status(request, "415 Unsupported Media Type");
        return httpd_resp_sendstr(request, "Send the frequency as a JSON integer");
    }
    char body[10] = {0};
    if (!request->content_len || request->content_len >= sizeof(body))
        return httpd_resp_send_err(request, HTTPD_400_BAD_REQUEST, "Invalid frequency");
    size_t received = 0;
    while (received < request->content_len) {
        int result = httpd_req_recv(request, body + received, request->content_len - received);
        if (result <= 0) return httpd_resp_send_err(request, HTTPD_400_BAD_REQUEST, "Incomplete frequency");
        received += (size_t)result;
    }
    unsigned long hz = strtoul(body, NULL, 10);
    if ((received > 1 && body[0] == '0') || strspn(body,"0123456789") != received || hz > P4_GPSDO_MAX_HZ ||
        !p4_gpsdo_frequency_valid((uint32_t)hz))
        return httpd_resp_send_err(request, HTTPD_400_BAD_REQUEST, "Use 0 or 2000000 to 20000000 Hz");
    xSemaphoreTake(lock, portMAX_DELAY);
    bool saved = (saved_sequence && hz == requested_hz) || persist_frequency((uint32_t)hz);
    if (saved) requested_hz = (uint32_t)hz;
    xSemaphoreGive(lock);
    if (!saved)
        return httpd_resp_send_err(request, HTTPD_500_INTERNAL_SERVER_ERROR,
                                   "Could not verify frequency in RTC EEPROM");
    return httpd_resp_sendstr(request, "Frequency saved");
}

esp_err_t p4_gpsdo_start(httpd_handle_t http, uint32_t (*gps_period)(void),
                         i2c_master_dev_handle_t storage, SemaphoreHandle_t storage_mutex) {
    lock = xSemaphoreCreateMutex();
    if (!lock) return ESP_ERR_NO_MEM;
    read_period = gps_period;
    eeprom = storage;
    eeprom_mutex = storage_mutex;
    load_frequency();
    const httpd_uri_t routes[] = {
        {.uri = "/gpsdo", .method = HTTP_GET, .handler = page},
        {.uri = "/api/gpsdo", .method = HTTP_GET, .handler = get},
        {.uri = "/api/gpsdo", .method = HTTP_POST, .handler = save},
    };
    for (size_t i = 0; i < sizeof(routes)/sizeof(routes[0]); ++i) {
        esp_err_t error = httpd_register_uri_handler(http, &routes[i]);
        if (error != ESP_OK) return error;
    }
    return xTaskCreate(worker, "gpsdo", 4096, NULL, 3, NULL) == pdPASS ? ESP_OK : ESP_ERR_NO_MEM;
}
