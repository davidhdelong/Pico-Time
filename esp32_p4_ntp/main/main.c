#include <assert.h>
#include <errno.h>
#include <math.h>
#include <stdlib.h>
#include <inttypes.h>
#include <stdio.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <sys/socket.h>
#include "freertos/FreeRTOS.h"
#include "freertos/queue.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "driver/gpio.h"
#include "driver/gpio_etm.h"
#include "driver/gptimer.h"
#include "driver/gptimer_etm.h"
#include "driver/uart.h"
#include "driver/uart_select.h"
#include "driver/i2c_master.h"
#include "driver/pulse_cnt.h"
#include "esp_etm.h"
#include "esp_eth.h"
#include "esp_event.h"
#include "esp_http_server.h"
#include "esp_log.h"
#include "esp_netif.h"
#include "esp_system.h"
#include "esp_heap_caps.h"
#include "esp_timer.h"
#include "esp_app_desc.h"
#include "esp_rom_serial_output.h"
#include "lwip/inet.h"
#include "board.h"
#include "gnss.h"
#include "p4_clock.h"
#if P4_GPSDO
#include "p4_gpsdo.h"
#endif
#include "p4_broadcast.h"
#include "p4_history.h"
#include "p4_capture.h"
#include "p4_ota.h"
#include "p4_hwntp.h"
#include "p4_ptp.h"
#include "p4_interleave.h"
#include "../../timezone_lookup.h"
#include "../../generated/timezone_data.h"

static const char *TAG = "esp32-p4-time";
static gptimer_handle_t edge_timer, read_timer;
static uint64_t read_origin_ns, origin_bound_ns;
static QueueHandle_t pps_queue, uart_queue, uart_stamps;
static bool uart_stamp_lost;
static uint32_t uart_stamp_faults;
enum { UART_BATCH_DEPTH = 64, UART_BATCH_THRESHOLD = 16, UART_IDLE_SYMBOLS = 2 };

static SemaphoreHandle_t state_mutex, status_mutex;
static p4_clock_t clock_state;
static p4_gnss_t gnss_state;
static p4_gnss_diagnostics_t gnss_diagnostics;
static bool link_up, ip_ready;
#if P4_NTP_BROADCAST
static uint32_t ntp_broadcast_destination;
static uint32_t ntp_broadcast_sent, ntp_broadcast_errors;
#endif
static bool receiver_configured = !P4_GNSS_UBX;
static char ip_address[16] = "0.0.0.0";
static uint64_t position_ns, navigation_ns;
static uint32_t queue_drops, ntp_requests, ntp_bad, ntp_limited, ntp_errors, http_requests, http_errors, uart_errors;
static uint32_t uart_fifo_overflows,uart_buffer_overflows,uart_frame_errors,uart_parity_errors;
static portMUX_TYPE trace_mux=portMUX_INITIALIZER_UNLOCKED;
#define UART_TRACE_CAPACITY 2048
static uint8_t *uart_trace;
static size_t uart_trace_count;
static bool uart_trace_active;
static uint32_t receiver_probe_requested,pps_probe_active;
enum { BRIDGE_NORMAL, BRIDGE_ENTER, BRIDGE_ACTIVE, BRIDGE_EXIT };
static unsigned gnss_bridge;
static i2c_master_dev_handle_t settings_eeprom;
static SemaphoreHandle_t settings_eeprom_mutex;
#if P4_GNSS_UBX
static unsigned constellation_mask, verified_constellation_mask;
static uint32_t gnss_settings_sequence;
static unsigned gnss_settings_slot;
#endif
static uint32_t gnss_ubx_frames,gnss_nmea_frames;
static uint32_t uart_rx_bytes, gnss_frames, gnss_utc_messages, config_attempts, config_acks, config_nacks, pps_edges;
/* Embedded as read-only flash data by ESP-IDF; no runtime assets/CDN. */
extern const char dashboard_html_start[] asm("_binary_dashboard_html_start");
static const char *const dashboard=dashboard_html_start;

static uint64_t IRAM_ATTR now_ns(void) {
    uint64_t ticks = 0;
    ESP_ERROR_CHECK(gptimer_get_raw_count(read_timer, &ticks));
    return read_origin_ns + ticks * P4_TICK_NS;
}
static void IRAM_ATTR on_pps(void *arg) {
    (void)arg;
    __atomic_add_fetch(&pps_edges,1,__ATOMIC_RELAXED);
    if (__atomic_load_n(&pps_probe_active,__ATOMIC_RELAXED) ||
        __atomic_load_n(&gnss_bridge,__ATOMIC_RELAXED) != BRIDGE_NORMAL) return;
    uint64_t ticks = 0;
    if (gptimer_get_captured_count(edge_timer, &ticks) != ESP_OK ||
        xQueueSendFromISR(pps_queue, &ticks, NULL) != pdTRUE)
        __atomic_add_fetch(&queue_drops, 1, __ATOMIC_RELAXED);
}
static void start_timers(void) {
    /* Software raw reads trigger a capture. Give them a separate timer so
     * HTTP/NTP cannot overwrite the PPS capture register before its ISR reads
     * it. Both timers use the same clock source and 10 MHz divider. */
    gptimer_config_t cfg = {.clk_src = GPTIMER_CLK_SRC_DEFAULT,
        .direction = GPTIMER_COUNT_UP, .resolution_hz = P4_TIMER_HZ};
    ESP_ERROR_CHECK(gptimer_new_timer(&cfg, &edge_timer));
    ESP_ERROR_CHECK(gptimer_new_timer(&cfg, &read_timer));
    uint32_t edge_hz, read_hz;
    ESP_ERROR_CHECK(gptimer_get_resolution(edge_timer, &edge_hz));
    ESP_ERROR_CHECK(gptimer_get_resolution(read_timer, &read_hz));
    assert(edge_hz == P4_TIMER_HZ && read_hz == P4_TIMER_HZ);
    ESP_ERROR_CHECK(gptimer_enable(edge_timer)); ESP_ERROR_CHECK(gptimer_enable(read_timer));
    ESP_ERROR_CHECK(gptimer_start(edge_timer));
    ESP_ERROR_CHECK(gptimer_start(read_timer));
    p4_capture_alignment_t alignment={0};
    for (unsigned i=0;i<64;++i) {
        uint64_t before,read,after;
        ESP_ERROR_CHECK(gptimer_get_raw_count(edge_timer,&before));
        ESP_ERROR_CHECK(gptimer_get_raw_count(read_timer,&read));
        ESP_ERROR_CHECK(gptimer_get_raw_count(edge_timer,&after));
        (void)p4_capture_align(&alignment,before,read,after,P4_TICK_NS);
    }
    assert(alignment.samples && alignment.bound_ns);
    read_origin_ns=alignment.origin_ns;origin_bound_ns=alignment.bound_ns;
    p4_clock_init(&clock_state, origin_bound_ns);
    pps_queue = xQueueCreate(16, sizeof(uint64_t)); assert(pps_queue);
    gpio_config_t io = {.pin_bit_mask = 1ULL << P4_GPS_PPS, .mode = GPIO_MODE_INPUT,
        /* F10N drives TIMEPULSE. Keep the host input unbiased, including at
         * startup when TIMEPULSE shares the receiver's SAFEBOOT_N function. */
        .pull_up_en = GPIO_PULLUP_DISABLE,
        .pull_down_en = P4_GNSS_UBX ? GPIO_PULLDOWN_DISABLE : GPIO_PULLDOWN_ENABLE,
        .intr_type = GPIO_INTR_POSEDGE};
    ESP_ERROR_CHECK(gpio_config(&io));
    gpio_etm_event_config_t ge = {.edge = GPIO_ETM_EVENT_EDGE_POS};
    esp_etm_event_handle_t event;
    ESP_ERROR_CHECK(gpio_new_etm_event(&ge, &event));
    ESP_ERROR_CHECK(gpio_etm_event_bind_gpio(event, P4_GPS_PPS));
    gptimer_etm_task_config_t tc = {.task_type = GPTIMER_ETM_TASK_CAPTURE};
    esp_etm_task_handle_t task;
    ESP_ERROR_CHECK(gptimer_new_etm_task(edge_timer, &tc, &task));
    esp_etm_channel_config_t cc = {0}; esp_etm_channel_handle_t channel;
    ESP_ERROR_CHECK(esp_etm_new_channel(&cc, &channel));
    ESP_ERROR_CHECK(esp_etm_channel_connect(channel, event, task));
    ESP_ERROR_CHECK(esp_etm_channel_enable(channel));
    ESP_ERROR_CHECK(gpio_install_isr_service(ESP_INTR_FLAG_IRAM));
    ESP_ERROR_CHECK(gpio_isr_handler_add(P4_GPS_PPS, on_pps, NULL));
    ESP_LOGI(TAG, "PPS GPIO%d; capture resolution %u ns; clock-map bound %llu ns", P4_GPS_PPS,
             P4_TICK_NS, (unsigned long long)origin_bound_ns);
}
static void timing_task(void *arg) {
    (void)arg; uint32_t previous_drops = 0;
    int32_t previous_compensation = 0;
    for (;;) {
        p4_ota_heartbeat(P4_UPDATE_PPS_LIVE);
        uint64_t ticks;
        if (xQueueReceive(pps_queue, &ticks, pdMS_TO_TICKS(100)) != pdTRUE) continue;
        uint64_t ns = ticks * P4_TICK_NS;
        xSemaphoreTake(state_mutex, portMAX_DELAY);
        if (__atomic_load_n(&gnss_bridge, __ATOMIC_ACQUIRE) != BRIDGE_NORMAL) {
            xSemaphoreGive(state_mutex);
            continue;
        }
        uint64_t now = now_ns();
        uint32_t drops = (unsigned)__atomic_load_n(&queue_drops, __ATOMIC_RELAXED);
        if (drops != previous_drops || now < ns || now - ns > 200000000ULL) {
            p4_clock_fault(&clock_state); previous_drops = drops;
            /* Retire the whole untrusted stream, not just its last entry. */
            while (xQueueReceive(pps_queue, &ticks, 0) == pdTRUE) {}
        } else {
            int32_t compensation = p4_ptp_pps_compensation();
            if (compensation != previous_compensation) {
                p4_clock_fault(&clock_state);
                previous_compensation = compensation;
            }
            if (compensation <= 0 || ns >= (uint64_t)compensation)
                p4_clock_pps(&clock_state, ns - (int64_t)compensation);
        }
        xSemaphoreGive(state_mutex);
    }
}
/* The RTC task is the only I2C owner. No blocking bus operation holds state_mutex. */
static i2c_master_dev_handle_t rtc_device;
static i2c_master_bus_handle_t rtc_bus;
typedef struct { uint64_t ns, bound_ns; uint32_t sequence; } signal_event_t;
static QueueHandle_t signal_queue;
static uint32_t signal_drops,signal_reports,signal_sequence;
static uint32_t signal_read_errors,signal_bound_errors,signal_queue_errors;
static uint32_t signal_lag_max,signal_compensated;
static bool signal_half;
static bool rtc_read_adapter(void *ctx,uint8_t reg,uint8_t *out,size_t n) {
    return i2c_master_transmit_receive(ctx,&reg,1,out,n,20)==ESP_OK;
}
static bool rtc_write_adapter(void *ctx,uint8_t reg,const uint8_t *data,size_t n) {
    uint8_t frame[20];if (n>sizeof(frame)-1) return false;
    frame[0]=reg;memcpy(frame+1,data,n);
    return i2c_master_transmit(ctx,frame,n+1,20)==ESP_OK;
}
static bool IRAM_ATTR on_signal(pcnt_unit_handle_t unit,const pcnt_watch_event_data_t *event,void *arg) {
    (void)arg;
    if(event->watch_point_value!=16384)return false;
    signal_half=!signal_half;
    /* The first half-period is not published and needs no timestamp. */
    if(signal_half)return false;
    ++signal_sequence;
    /* High-limit events reset the non-accumulating counter to zero. Its
     * current value bounds IRQ latency in 32k cycles. Count/read brackets and
     * 31 us per cycle conservatively cover the permitted oscillator range. */
    uint64_t before=now_ns();int count=0;
    bool read=pcnt_unit_get_count(unit,&count)==ESP_OK;
    uint64_t after=now_ns();
    uint64_t edge=0,bound=0;
    if(!read) {
        __atomic_add_fetch(&signal_read_errors,1,__ATOMIC_RELAXED);
        __atomic_add_fetch(&signal_drops,1,__ATOMIC_RELAXED);return false;
    }
    if(count>=0 && (uint32_t)count>__atomic_load_n(&signal_lag_max,__ATOMIC_RELAXED))
        __atomic_store_n(&signal_lag_max,(uint32_t)count,__ATOMIC_RELAXED);
    if(!p4_rtc_capture_time(count,before,after,&edge,&bound)) {
        __atomic_add_fetch(&signal_bound_errors,1,__ATOMIC_RELAXED);
        __atomic_add_fetch(&signal_drops,1,__ATOMIC_RELAXED);return false;
    }
    if(count>2)__atomic_add_fetch(&signal_compensated,1,__ATOMIC_RELAXED);
    signal_event_t v={.ns=edge,.bound_ns=bound,.sequence=signal_sequence};BaseType_t wake=pdFALSE;
    __atomic_add_fetch(&signal_reports,1,__ATOMIC_RELAXED);
    if(xQueueSendFromISR(signal_queue,&v,&wake)!=pdTRUE) {
        __atomic_add_fetch(&signal_queue_errors,1,__ATOMIC_RELAXED);
        __atomic_add_fetch(&signal_drops,1,__ATOMIC_RELAXED);
    }
    return wake==pdTRUE;
}
static void rtc_capture_task(void *arg) {
    (void)arg;uint32_t seen_signal=0;
    for(;;) {
        signal_event_t signal;
        bool ready=xQueueReceive(signal_queue,&signal,pdMS_TO_TICKS(20))==pdTRUE;
        uint32_t drops=__atomic_load_n(&signal_drops,__ATOMIC_RELAXED);
        if(drops!=seen_signal) {
            xSemaphoreTake(state_mutex,portMAX_DELAY);
            p4_rtc_invalidate(&clock_state.rtc);++clock_state.rtc.capture_faults;
            xSemaphoreGive(state_mutex);seen_signal=drops;
            while(xQueueReceive(signal_queue,&signal,0)==pdTRUE){}
            continue;
        }
        if(!ready)continue;
        xSemaphoreTake(state_mutex,portMAX_DELAY);
        uint64_t now=now_ns();
        if(now<signal.ns || now-signal.ns>100000000ULL) {
            p4_rtc_invalidate(&clock_state.rtc);++clock_state.rtc.capture_faults;
        } else {
            p4_sample_t sample=p4_clock_sample(&clock_state,now);
            p4_rtc_counter(&clock_state.rtc,signal.ns,signal.sequence,signal.bound_ns,sample.locked,
                clock_state.trusted_ns,clock_state.trusted_epoch_s,clock_state.frequency_period_ns,
                clock_state.samples,sample.uncertainty.total_ns);
        }
        xSemaphoreGive(state_mutex);
    }
}
static bool rtc_apply_aging(const p4_rtc_bus_t *bus, int8_t current, int8_t target) {
    if (!p4_rtc_write_aging(bus,current,target)) return false;
    uint64_t started=now_ns();
    bool requested=false;
    while (now_ns()-started<2000000000ULL) {
        bool complete;
        if (!p4_rtc_aging_conversion(bus,target,&requested,&complete)) return false;
        if (complete) return true;
        vTaskDelay(pdMS_TO_TICKS(10));
    }
    return false;
}
static void rtc_bus_task(void *arg) {
    (void)arg;p4_rtc_bus_t bus={.ctx=rtc_device,.read=rtc_read_adapter,.write=rtc_write_adapter};
    bool configured=false;
    for (;;) {
        p4_rtc_registers_t v={0};bool changed=false;
        bool ok=(configured || i2c_master_probe(rtc_bus,0x68,20)==ESP_OK) && p4_rtc_read(&bus,&v);
        if (ok && (!configured || (v.control&0xdf)!=0x04 || !(v.status&8))) {
            changed=true;configured=p4_rtc_configure(&bus);ok=configured && p4_rtc_read(&bus,&v);
        }
        if (!ok) configured=false;
        uint64_t now=now_ns();bool set=false,trim=false;int64_t epoch=0;
        int8_t target=0;
        xSemaphoreTake(state_mutex,portMAX_DELAY);
        if (changed) p4_rtc_invalidate(&clock_state.rtc);
        p4_rtc_update(&clock_state.rtc,&v,ok,now);
        p4_sample_t sample=p4_clock_sample(&clock_state,now_ns());
        if (ok && sample.locked && (!clock_state.rtc.calendar_valid || llabs(v.epoch_s-sample.time.unix_sec)>=5)) {
            epoch=sample.time.unix_sec;set=true;
            p4_rtc_invalidate(&clock_state.rtc);clock_state.rtc.calendar_valid=false;
        } else if (ok) {
            trim=p4_rtc_begin_aging(&clock_state.rtc,sample.locked,now_ns(),&target);
        }
        xSemaphoreGive(state_mutex);
        if (set) {
            bool written=p4_rtc_set_calendar(&bus,epoch);
            ok=written && p4_rtc_read(&bus,&v);
            xSemaphoreTake(state_mutex,portMAX_DELAY);
            if (ok) ++clock_state.rtc.writes;else ++clock_state.rtc.write_errors;
            p4_rtc_update(&clock_state.rtc,&v,ok,now_ns());
            xSemaphoreGive(state_mutex);
        } else if (trim) {
            bool applied=rtc_apply_aging(&bus,v.aging,target);
            ok=p4_rtc_read(&bus,&v);
            xSemaphoreTake(state_mutex,portMAX_DELAY);
            p4_rtc_update(&clock_state.rtc,&v,ok,now_ns());
            p4_rtc_finish_aging(&clock_state.rtc,applied && ok && v.aging==target &&
                clock_state.rtc.calendar_valid && v.control==0x04 && (v.status&0x8c)==0x08);
            xSemaphoreGive(state_mutex);
        }
        vTaskDelay(pdMS_TO_TICKS(1000));
    }
}
#if P4_GNSS_UBX
/* Dedicated AT24C32 slots. Each record fits within one 32-byte page. */
static const uint16_t gnss_slot_address[] = {0x0e00, 0x0e20};

static bool constellation_mask_valid(unsigned mask) {
    return mask <= 63 && (mask == 0 || (mask & 1));
}

static bool gnss_eeprom_read(unsigned slot, uint8_t data[12]) {
    uint16_t address = gnss_slot_address[slot];
    uint8_t pointer[] = {address >> 8, address};
    return i2c_master_transmit_receive(settings_eeprom, pointer, sizeof(pointer), data, 12, 30) == ESP_OK;
}

static void start_gnss_settings(void) {
    if (!settings_eeprom) return;
    for (unsigned slot = 0; slot < 2; ++slot) {
        uint8_t data[12];
        if (!gnss_eeprom_read(slot, data) || memcmp(data, "PGN1", 4)) continue;
        unsigned mask = data[4];
        uint32_t sequence = data[6] | (uint32_t)data[7] << 8 |
                            (uint32_t)data[8] << 16 | (uint32_t)data[9] << 24;
        uint16_t check = (uint16_t)(sequence ^ (sequence >> 16) ^ mask ^ 0x9d8b);
        if ((unsigned)data[4] + data[5] != 255 || !constellation_mask_valid(mask) ||
            check != (data[10] | (uint16_t)data[11] << 8)) continue;
        if (!gnss_settings_sequence || (int32_t)(sequence - gnss_settings_sequence) > 0) {
            gnss_settings_sequence = sequence;
            gnss_settings_slot = slot;
            constellation_mask = mask;
        }
    }
}

static bool save_gnss_mask(unsigned mask) {
    if (!settings_eeprom || !constellation_mask_valid(mask)) return false;
    xSemaphoreTake(settings_eeprom_mutex, portMAX_DELAY);
    bool written = true;
    if (mask != __atomic_load_n(&constellation_mask, __ATOMIC_ACQUIRE) || !gnss_settings_sequence) {
        unsigned slot = gnss_settings_slot ^ 1;
        uint32_t sequence = gnss_settings_sequence + 1;
        if (!sequence) sequence = 1;
        uint16_t check = (uint16_t)(sequence ^ (sequence >> 16) ^ mask ^ 0x9d8b);
        uint16_t address = gnss_slot_address[slot];
        uint8_t record[] = {address >> 8, address, 'P','G','N','1', mask, (uint8_t)~mask,
                            sequence, sequence >> 8, sequence >> 16, sequence >> 24, check, check >> 8};
        uint8_t readback[12];
        written = i2c_master_transmit(settings_eeprom, record, sizeof(record), 30) == ESP_OK;
        if (written) {
            vTaskDelay(pdMS_TO_TICKS(12) + 1);
            written = gnss_eeprom_read(slot, readback) && !memcmp(record + 2, readback, sizeof(readback));
        }
        if (written) {
            gnss_settings_sequence = sequence;
            gnss_settings_slot = slot;
            __atomic_store_n(&constellation_mask, mask, __ATOMIC_RELEASE);
        }
    }
    xSemaphoreGive(settings_eeprom_mutex);
    return written;
}
#endif

static void start_settings_eeprom(void) {
    settings_eeprom_mutex = xSemaphoreCreateMutex();
    assert(settings_eeprom_mutex);
    if (i2c_master_probe(rtc_bus, 0x57, 20) != ESP_OK) return;
    const i2c_device_config_t config = {
        .dev_addr_length = I2C_ADDR_BIT_LEN_7, .device_address = 0x57, .scl_speed_hz = 100000,
    };
    if (i2c_master_bus_add_device(rtc_bus, &config, &settings_eeprom) != ESP_OK)
        settings_eeprom = NULL;
}

static void start_rtc(void) {
    i2c_master_bus_config_t cfg={.i2c_port=I2C_NUM_0,.sda_io_num=P4_RTC_SDA,.scl_io_num=P4_RTC_SCL,
        .clk_source=I2C_CLK_SRC_DEFAULT,.glitch_ignore_cnt=7,.flags.enable_internal_pullup=true};
    ESP_ERROR_CHECK(i2c_new_master_bus(&cfg,&rtc_bus));
    i2c_device_config_t device={.dev_addr_length=I2C_ADDR_BIT_LEN_7,.device_address=0x68,.scl_speed_hz=100000};
    ESP_ERROR_CHECK(i2c_master_bus_add_device(rtc_bus,&device,&rtc_device));
    signal_queue=xQueueCreate(8,sizeof(signal_event_t));assert(signal_queue);
    gpio_config_t pin={.pin_bit_mask=1ULL<<P4_RTC_32K,.mode=GPIO_MODE_INPUT,
        .pull_up_en=GPIO_PULLUP_ENABLE,.pull_down_en=GPIO_PULLDOWN_DISABLE,.intr_type=GPIO_INTR_DISABLE};
    ESP_ERROR_CHECK(gpio_config(&pin));
    pcnt_unit_config_t pc={.low_limit=-1,.high_limit=16384,.intr_priority=3};pcnt_unit_handle_t counter;
    ESP_ERROR_CHECK(pcnt_new_unit(&pc,&counter));
    pcnt_glitch_filter_config_t filter={.max_glitch_ns=1000};
    ESP_ERROR_CHECK(pcnt_unit_set_glitch_filter(counter,&filter));
    pcnt_chan_config_t ch={.edge_gpio_num=P4_RTC_32K,.level_gpio_num=-1};pcnt_channel_handle_t input;
    ESP_ERROR_CHECK(pcnt_new_channel(counter,&ch,&input));
    ESP_ERROR_CHECK(gpio_pullup_en(P4_RTC_32K));
    ESP_ERROR_CHECK(pcnt_channel_set_edge_action(input,PCNT_CHANNEL_EDGE_ACTION_INCREASE,PCNT_CHANNEL_EDGE_ACTION_HOLD));
    ESP_ERROR_CHECK(pcnt_channel_set_level_action(input,PCNT_CHANNEL_LEVEL_ACTION_KEEP,PCNT_CHANNEL_LEVEL_ACTION_KEEP));
    ESP_ERROR_CHECK(pcnt_unit_add_watch_point(counter,16384));
    pcnt_event_callbacks_t callbacks={.on_reach=on_signal};ESP_ERROR_CHECK(pcnt_unit_register_event_callbacks(counter,&callbacks,NULL));
    ESP_ERROR_CHECK(pcnt_unit_enable(counter));ESP_ERROR_CHECK(pcnt_unit_clear_count(counter));ESP_ERROR_CHECK(pcnt_unit_start(counter));
    assert(xTaskCreate(rtc_capture_task,"rtc-capture",6144,NULL,17,NULL)==pdPASS);
    assert(xTaskCreate(rtc_bus_task,"rtc-i2c",4096,NULL,8,NULL)==pdPASS);
}

static p4_ptp_reference_t ptp_reference(void) {
    xSemaphoreTake(state_mutex, portMAX_DELAY);
    uint64_t now = now_ns();
    p4_ptp_reference_t p = {.view=p4_clock_read_view(&clock_state,now),
        .last_pps_ns=clock_state.trusted_raw_ns,.last_gnss_ns=clock_state.message_ns,
        .gnss_epoch=clock_state.trusted_epoch_s,.rejected=clock_state.rejected,
        .phase_ns=clock_state.phase.residual_ns,.filtered_ns=clock_state.phase.displacement_ns,
        .raw_ppb=(int32_t)((int64_t)clock_state.frequency_period_ns - 1000000000LL),
        .phase_valid=clock_state.phase.active};
    const p4_rtc_t *r = &clock_state.rtc;
    p.calendar_conflict = p.view.sample.locked && r->calendar_valid && now >= r->calendar_ns &&
        now - r->calendar_ns < 2500000000ULL && r->calendar_s > p.view.sample.time.unix_sec + 86400;
    p.phase_valid &= p.view.sample.locked;
    xSemaphoreGive(state_mutex);
    return p;
}
static void ethernet_event(void *arg, esp_event_base_t base, int32_t id, void *data) {
    (void)arg;
    xSemaphoreTake(state_mutex, portMAX_DELAY);
    if (base == ETH_EVENT) {
        if (id == ETHERNET_EVENT_CONNECTED) {link_up = true;p4_ptp_link(true);}
        if (id == ETHERNET_EVENT_DISCONNECTED || id == ETHERNET_EVENT_STOP) {
            p4_ptp_link(false);
            link_up = ip_ready = false; strcpy(ip_address, "0.0.0.0");p4_hwntp_set_ip(0);
        }
    } else if (base == IP_EVENT && id == IP_EVENT_ETH_GOT_IP) {
        ip_event_got_ip_t *e = data;
        snprintf(ip_address, sizeof(ip_address), IPSTR, IP2STR(&e->ip_info.ip));
#if P4_NTP_BROADCAST
        ntp_broadcast_destination = htonl(p4_broadcast_address(ntohl(e->ip_info.ip.addr),
            ntohl(e->ip_info.netmask.addr)));
#endif
        ip_ready = true;p4_hwntp_set_ip(e->ip_info.ip.addr); ESP_LOGI(TAG, "NTP UDP/123; dashboard http://%s/", ip_address);
    } else if (base == IP_EVENT && id == IP_EVENT_ETH_LOST_IP) {ip_ready=false;p4_hwntp_set_ip(0);}
    xSemaphoreGive(state_mutex);
}
static void start_ethernet(void) {
    ESP_ERROR_CHECK(esp_netif_init()); ESP_ERROR_CHECK(esp_event_loop_create_default());
    ESP_ERROR_CHECK(esp_event_handler_register(ETH_EVENT, ESP_EVENT_ANY_ID, ethernet_event, NULL));
    ESP_ERROR_CHECK(esp_event_handler_register(IP_EVENT, IP_EVENT_ETH_GOT_IP, ethernet_event, NULL));
    ESP_ERROR_CHECK(esp_event_handler_register(IP_EVENT, IP_EVENT_ETH_LOST_IP, ethernet_event, NULL));
    eth_mac_config_t mc = ETH_MAC_DEFAULT_CONFIG();
    mc.rx_task_stack_size=4096; /* Bounded NTP frame copy plus normal netif forwarding. */
    eth_esp32_emac_config_t ec = ETH_ESP32_EMAC_DEFAULT_CONFIG();
    ec.smi_gpio.mdc_num = P4_ETH_MDC; ec.smi_gpio.mdio_num = P4_ETH_MDIO;
    eth_phy_config_t pc = ETH_PHY_DEFAULT_CONFIG();
    pc.phy_addr = -1; pc.reset_gpio_num = P4_ETH_PHY_RESET;
    esp_eth_mac_t *mac = esp_eth_mac_new_esp32(&ec, &mc);
    /* IDF 6's IEEE 802.3 generic PHY driver supports the onboard IP101. */
    esp_eth_phy_t *phy = esp_eth_phy_new_generic(&pc); assert(mac && phy);
    esp_eth_config_t config = ETH_DEFAULT_CONFIG(mac, phy); esp_eth_handle_t eth;
    ESP_ERROR_CHECK(esp_eth_driver_install(&config, &eth));
    esp_netif_config_t nc = ESP_NETIF_DEFAULT_ETH(); esp_netif_t *netif = esp_netif_new(&nc); assert(netif);
    ESP_ERROR_CHECK(esp_netif_set_hostname(netif, "esp32-p4-time"));
    ESP_ERROR_CHECK(esp_netif_attach(netif, esp_eth_new_netif_glue(eth)));
    esp_err_t timestamping=p4_hwntp_init(eth,mac,netif,now_ns);
    if(timestamping!=ESP_OK)ESP_LOGW(TAG,"MAC timestamping unavailable (%s); using socket timestamps",esp_err_to_name(timestamping));
    p4_ptp_init(eth,timestamping == ESP_OK,now_ns,ptp_reference);
    ESP_ERROR_CHECK(esp_eth_start(eth));
}
static void accept_gnss(p4_gnss_t msg, uint64_t first_ns) {
    if (msg.time_valid) __atomic_add_fetch(&gnss_utc_messages,1,__ATOMIC_RELAXED);
    xSemaphoreTake(state_mutex, portMAX_DELAY);
    /* RMC has no satellite count; preserve the most recent GGA count. */
    if (msg.satellites_valid) gnss_state.satellites = msg.satellites;
    gnss_state.fix = msg.fix;navigation_ns=first_ns;
    if (msg.position_valid) {
        gnss_state.latitude = msg.latitude; gnss_state.longitude = msg.longitude;
        gnss_state.position_valid = true; position_ns = first_ns;
    }
    if (msg.time_valid && receiver_configured) (void)p4_clock_utc(&clock_state, msg.epoch_s, first_ns);
    xSemaphoreGive(state_mutex);
}
#if !P4_GNSS_UBX
static void send_nmea(const char *body) {
    unsigned ck = 0; for (const char *p = body; *p; ++p) ck ^= (unsigned char)*p;
    char frame[128]; int n = snprintf(frame, sizeof(frame), "$%s*%02X\r\n", body, ck);
    assert(n > 0 && n < (int)sizeof(frame));
    uart_write_bytes(UART_NUM_1, frame, n); ESP_ERROR_CHECK(uart_wait_tx_done(UART_NUM_1, pdMS_TO_TICKS(200)));
}
#endif
#if P4_GNSS_UBX
static void poll_ubx_config(unsigned mask) {
    uint8_t frame[160];
    size_t n = p4_gnss_ubx_config_poll(frame, sizeof(frame), mask);
    assert(n);
    uart_write_bytes(UART_NUM_1, frame, n);
}

static void configure_ubx(void) {
    char port[96];size_t port_n=p4_gnss_ubx_uart_config(port,sizeof(port));assert(port_n);
    __atomic_add_fetch(&config_attempts,1,__ATOMIC_RELAXED);
    uart_write_bytes(UART_NUM_1,port,port_n);
    ESP_ERROR_CHECK(uart_wait_tx_done(UART_NUM_1,pdMS_TO_TICKS(200)));
    vTaskDelay(pdMS_TO_TICKS(100));
    static const uint8_t version[] = {0xb5,0x62,0x0a,0x04,0,0,0x0e,0x34};
    uart_write_bytes(UART_NUM_1, version, sizeof(version));
    poll_ubx_config(__atomic_load_n(&constellation_mask, __ATOMIC_ACQUIRE));
}
#endif
/* Read-only identity poll plus the NAV-PVT enable command used by the Pico.
 * This diagnostic does not qualify UTC or save receiver settings. */
static void probe_receiver(void) {
    static const uint8_t version[] = {0xb5,0x62,0x0a,0x04,0,0,0x0e,0x34};
    uint8_t msg[] = {0xb5,0x62,0x06,0x01,8,0,1,7,0,1,0,0,0,0,0,0};
    uint8_t a=0,b=0;for(size_t i=2;i<sizeof(msg)-2;++i){a+=msg[i];b+=a;}
    msg[14]=a;msg[15]=b;
    uart_write_bytes(UART_NUM_1,version,sizeof(version));
    uart_write_bytes(UART_NUM_1,msg,sizeof(msg));
    ESP_ERROR_CHECK(uart_wait_tx_done(UART_NUM_1,pdMS_TO_TICKS(200)));
}
/* The IDF driver calls this in the RX ISR, before it puts the matching
 * UART_DATA event on uart_queue. That event supplies the batch length. */
static void IRAM_ATTR stamp_uart_rx(uart_port_t port, uart_select_notif_t event, BaseType_t *wake) {
    if (port != UART_NUM_1 || event != UART_SELECT_READ_NOTIF ||
        __atomic_load_n(&gnss_bridge,__ATOMIC_RELAXED) != BRIDGE_NORMAL) return;
    uint64_t at = now_ns();
    if (uxQueueMessagesWaitingFromISR(uart_queue) >= UART_BATCH_DEPTH ||
        xQueueSendFromISR(uart_stamps, &at, wake) != pdTRUE)
        __atomic_store_n(&uart_stamp_lost, true, __ATOMIC_RELEASE);
}

typedef struct {
    uint8_t data[128];
    unsigned next, count;
    uint64_t last_ns;
} uart_batch_t;

static void reset_uart_rx(void) {
    /* RX ISR and the GNSS task are pinned to the same CPU. Keep the driver
     * byte FIFO, its event queue and our timestamp queue in lockstep. */
    ESP_ERROR_CHECK(uart_disable_rx_intr(UART_NUM_1));
    xQueueReset(uart_queue);
    xQueueReset(uart_stamps);
    __atomic_store_n(&uart_stamp_lost, false, __ATOMIC_RELEASE);
    ESP_ERROR_CHECK(uart_flush_input(UART_NUM_1));
    ESP_ERROR_CHECK(uart_enable_rx_intr(UART_NUM_1));
}

static int stamped_uart_byte(uart_batch_t *batch, uint8_t *byte, uint64_t *at) {
    const uint32_t baud = P4_GNSS_UBX ? P4_UBX_BAUD : 115200;
    const uint64_t character_ns = (10000000000ULL + baud / 2) / baud;
    if (__atomic_load_n(&uart_stamp_lost, __ATOMIC_ACQUIRE)) goto lost;
    if (batch->next == batch->count) {
        uart_event_t event;
        if (xQueueReceive(uart_queue, &event, pdMS_TO_TICKS(10)) != pdTRUE) return 0;
        if (event.type == UART_FIFO_OVF) __atomic_add_fetch(&uart_fifo_overflows, 1, __ATOMIC_RELAXED);
        else if (event.type == UART_BUFFER_FULL) __atomic_add_fetch(&uart_buffer_overflows, 1, __ATOMIC_RELAXED);
        else if (event.type == UART_FRAME_ERR) __atomic_add_fetch(&uart_frame_errors, 1, __ATOMIC_RELAXED);
        else if (event.type == UART_PARITY_ERR) __atomic_add_fetch(&uart_parity_errors, 1, __ATOMIC_RELAXED);
        if (event.type != UART_DATA) goto lost;
        if (!event.size || event.size > sizeof(batch->data) ||
            xQueueReceive(uart_stamps, &batch->last_ns, 0) != pdTRUE ||
            uart_read_bytes(UART_NUM_1, batch->data, event.size, 0) != (int)event.size) goto lost;
        if (event.timeout_flag && batch->last_ns >= UART_IDLE_SYMBOLS * character_ns)
            batch->last_ns -= UART_IDLE_SYMBOLS * character_ns;
        batch->next = 0;
        batch->count = event.size;
    }
    /* Estimate RX completion of each byte from the bounded ISR batch. Drop
     * pre-start observations instead of fabricating a monotonic stamp. */
    uint64_t back = (batch->count - 1 - batch->next) * character_ns;
    if (batch->last_ns <= back) goto lost;
    *byte = batch->data[batch->next++];
    *at = batch->last_ns - back;
    return 1;
lost:
    batch->next = batch->count = 0;
    __atomic_add_fetch(&uart_stamp_faults, 1, __ATOMIC_RELAXED);
    reset_uart_rx();
    return -1;
}

static void gnss_task(void *arg) {
    (void)arg;
    static ubx_parser_t parser; static ubx_frame_t frame;
    ubx_parser_init(&parser);
    char line[192]; size_t used = 0; uint64_t first_ns = 0;
    uart_batch_t batch = {0};
    uint64_t last_pvt_utc_ns = 0;
#if P4_GNSS_UBX
    uint64_t last_config=now_ns(), last_leap_poll=0, verify_after=0;
    enum { CONFIG_PROBE, CONFIG_ACK, CONFIG_VERIFY, CONFIG_READY } config_phase = CONFIG_PROBE;
    unsigned mask = __atomic_load_n(&constellation_mask, __ATOMIC_ACQUIRE);
#endif
    for (;;) {
        p4_ota_heartbeat(P4_UPDATE_GNSS_LIVE);
#if P4_GNSS_UBX
        unsigned bridge = __atomic_load_n(&gnss_bridge, __ATOMIC_ACQUIRE);
        if (bridge == BRIDGE_ENTER) {
            xSemaphoreTake(state_mutex, portMAX_DELAY);
            receiver_configured = false;
            p4_clock_fault(&clock_state);
            xQueueReset(pps_queue);
            xSemaphoreGive(state_mutex);
            ESP_ERROR_CHECK(uart_wait_tx_done(UART_NUM_1,pdMS_TO_TICKS(500)));
            reset_uart_rx();
            __atomic_store_n(&gnss_bridge, BRIDGE_ACTIVE, __ATOMIC_RELEASE);
        }
        if (bridge == BRIDGE_EXIT) {
            ESP_ERROR_CHECK(uart_set_baudrate(UART_NUM_1, P4_UBX_BAUD));
            reset_uart_rx();
            batch = (uart_batch_t){0};
            used = first_ns = 0;
            ubx_parser_init(&parser);
            config_phase = CONFIG_PROBE;
            verify_after = 0;
            last_config = now_ns();
            mask = __atomic_load_n(&constellation_mask, __ATOMIC_ACQUIRE);
            __atomic_store_n(&gnss_bridge, BRIDGE_NORMAL, __ATOMIC_RELEASE);
            configure_ubx();
            continue;
        }
        if (bridge != BRIDGE_NORMAL) {
            vTaskDelay(pdMS_TO_TICKS(10));
            continue;
        }
#endif
        if (__atomic_exchange_n(&receiver_probe_requested,0,__ATOMIC_RELAXED)) probe_receiver();
#if P4_GNSS_UBX
        uint64_t tick=now_ns();
        unsigned requested_mask = __atomic_load_n(&constellation_mask, __ATOMIC_ACQUIRE);
        if (mask != requested_mask) {
            mask = requested_mask;
            xSemaphoreTake(state_mutex, portMAX_DELAY);
            receiver_configured = false;
            p4_clock_fault(&clock_state);
            xSemaphoreGive(state_mutex);
            config_phase = CONFIG_PROBE;
            verify_after = 0;
            last_config = tick;
            configure_ubx();
        }
        if (verify_after && tick >= verify_after) {
            verify_after = 0;
            poll_ubx_config(mask);
        }
        if (!verify_after && (!last_leap_poll || tick-last_leap_poll >= 60ULL * P4_PTP_NS)) {
            static const uint8_t poll[] = {0xb5,0x62,0x01,0x26,0,0,0x27,0x76};
            uart_write_bytes(UART_NUM_1,poll,sizeof(poll));
            last_leap_poll=tick;
        }
        if (tick-last_config>=5000000000ULL) {
            last_config=tick;
            xSemaphoreTake(state_mutex,portMAX_DELAY);bool configured=receiver_configured;xSemaphoreGive(state_mutex);
            if (!configured) { config_phase = CONFIG_PROBE; configure_ubx(); }
        }
#endif
        uint8_t byte;
        uint64_t received;
        int ingress = stamped_uart_byte(&batch, &byte, &received);
        if (ingress < 0) {
            used = 0;
            first_ns = 0;
            ubx_parser_init(&parser);
            __atomic_add_fetch(&uart_errors, 1, __ATOMIC_RELAXED);
            xSemaphoreTake(state_mutex, portMAX_DELAY);
            p4_clock_fault(&clock_state);
            xSemaphoreGive(state_mutex);
        }
        if (ingress <= 0) continue;
        __atomic_add_fetch(&uart_rx_bytes,1,__ATOMIC_RELAXED);
        if (__atomic_load_n(&uart_trace_active, __ATOMIC_RELAXED)) {
            portENTER_CRITICAL(&trace_mux);
            if (uart_trace && uart_trace_count < UART_TRACE_CAPACITY)
                uart_trace[uart_trace_count++] = byte;
            portEXIT_CRITICAL(&trace_mux);
        }
        if (P4_GNSS_UBX) {
            if (ubx_parser_feed(&parser, byte, received, &frame)) {
                __atomic_add_fetch(&gnss_frames,1,__ATOMIC_RELAXED);
                __atomic_add_fetch(&gnss_ubx_frames,1,__ATOMIC_RELAXED);
#if P4_GNSS_UBX
                if (frame.cls == 0x0a && frame.id == 0x04 && frame.len >= 40) {
                    ESP_LOGI(TAG, "GNSS software %.30s hardware %.10s",
                             (const char *)frame.payload, (const char *)frame.payload + 30);
                    for (size_t i = 40; i + 30 <= frame.len; i += 30) {
                        const char *entry = (const char *)frame.payload + i;
                        if (!strncmp(entry, "MOD=", 4) || !strncmp(entry, "FWVER=", 6) ||
                            !strncmp(entry, "PROTVER=", 8)) ESP_LOGI(TAG, "GNSS %.30s", entry);
                    }
                }
                if (config_phase == CONFIG_PROBE && p4_gnss_profile_readback(&frame, false, mask) &&
                    !p4_gnss_profile_readback(&frame, true, mask)) {
                    uint8_t settings[192];
                    size_t n = p4_gnss_ubx_profile(settings, sizeof(settings), mask);
                    assert(n);
                    uart_write_bytes(UART_NUM_1, settings, n);
                    config_phase = CONFIG_ACK;
                }
                bool accepted;
                if (config_phase == CONFIG_ACK && p4_gnss_config_ack(&frame, &accepted)) {
                    if (accepted) {
                        __atomic_add_fetch(&config_acks,1,__ATOMIC_RELAXED);
                        config_phase = CONFIG_VERIFY;
                        verify_after = now_ns() + 550000000ULL;
                    } else {
                        __atomic_add_fetch(&config_nacks,1,__ATOMIC_RELAXED);
                        config_phase = CONFIG_PROBE;
                    }
                }
                if ((config_phase == CONFIG_VERIFY || config_phase == CONFIG_PROBE) &&
                    p4_gnss_profile_readback(&frame, true, mask)) {
                    xSemaphoreTake(state_mutex, portMAX_DELAY);
                    receiver_configured = true;
                    verified_constellation_mask = mask;
                    xSemaphoreGive(state_mutex);
                    config_phase = CONFIG_READY;
                    ESP_LOGI(TAG, "Verified receiver configuration in RAM");
                }
#endif
                xSemaphoreTake(state_mutex,portMAX_DELAY);
                (void)p4_gnss_diagnostics_ubx(&gnss_diagnostics,&frame,frame.first_byte_ns);
                ubx_tim_tp_t pulse;
                if(receiver_configured && ubx_decode_tim_tp(&frame,&pulse))
                    (void)p4_clock_tim_tp(&clock_state,&pulse,frame.first_byte_ns);
                int64_t utc_epoch;
                if (receiver_configured &&
                    !timing_edge_fresh(frame.first_byte_ns, last_pvt_utc_ns, 1500000000ULL) &&
                    p4_gnss_timeutc(&frame, &gnss_diagnostics.pulse, gnss_diagnostics.pulse_ns, &utc_epoch) &&
                    clock_state.association_edge_ns != clock_state.edge_ns &&
                    p4_clock_utc(&clock_state, utc_epoch, frame.first_byte_ns)) {
                    ++gnss_diagnostics.timeutc_accepted;
                    __atomic_add_fetch(&gnss_utc_messages, 1, __ATOMIC_RELAXED);
                }
                bool leap_message = P4_GNSS_UBX && frame.cls == 0x01 && frame.id == 0x26 &&
                                    receiver_configured && clock_state.trusted_epoch_s >= P4_PTP_MIN_EPOCH &&
                                    frame.first_byte_ns >= clock_state.trusted_raw_ns &&
                                    frame.first_byte_ns-clock_state.trusted_raw_ns < 2500000000ULL;
                if (leap_message && p4_ptp_observe_leap(frame.payload, frame.len, clock_state.trusted_epoch_s)) {
                    /* Withdraw inherited epochs while re-acquiring after a confirmed leap.
                     * The time step occurs with both precision services unavailable. */
                    p4_clock_fault(&clock_state);
                    p4_rtc_invalidate(&clock_state.rtc);
                    memset(&clock_state.continuity,0,sizeof(clock_state.continuity));
                }
                xSemaphoreGive(state_mutex);
                p4_gnss_t msg;
                if (p4_gnss_ubx(&frame, &msg)) {
                    if (msg.time_valid) last_pvt_utc_ns = frame.first_byte_ns;
                    accept_gnss(msg, frame.first_byte_ns);
                }
            }
        }
        /* NMEA is also observed in UBX builds for diagnosis/navigation, but it
         * cannot bypass the configured UBX NAV-PVT UTC acceptance path. */
        {
            if (byte == '$') { used = 0; first_ns = received; }
            if (byte == '\r') continue;
            if (byte == '\n') {
                if (used) { line[used] = 0;
                    if (!P4_GNSS_UBX) {
                        xSemaphoreTake(state_mutex,portMAX_DELAY);
                        (void)p4_gnss_diagnostics_nmea(&gnss_diagnostics,line,first_ns);
                        xSemaphoreGive(state_mutex);
                    }
                    p4_gnss_t msg; if (p4_gnss_nmea(line, &msg)) {
                    __atomic_add_fetch(&gnss_frames,1,__ATOMIC_RELAXED);
                    __atomic_add_fetch(&gnss_nmea_frames,1,__ATOMIC_RELAXED);
                    if (P4_GNSS_UBX) msg.time_valid=false;
                    accept_gnss(msg,first_ns);
                } }
                used = 0; first_ns = 0;
            } else if (first_ns && used < sizeof(line) - 1) line[used++] = (char)byte;
            else { used = 0; first_ns = 0; }
        }
    }
}
static void start_gnss(void) {
    uart_config_t cfg = {.baud_rate = P4_GNSS_UBX ? P4_UBX_BAUD : 9600,
        .data_bits = UART_DATA_8_BITS, .parity = UART_PARITY_DISABLE, .stop_bits = UART_STOP_BITS_1,
        .flow_ctrl = UART_HW_FLOWCTRL_DISABLE, .source_clk = UART_SCLK_DEFAULT};
    ESP_ERROR_CHECK(uart_param_config(UART_NUM_1, &cfg));
    ESP_ERROR_CHECK(uart_set_pin(UART_NUM_1, P4_GPS_TX, P4_GPS_RX, UART_PIN_NO_CHANGE, UART_PIN_NO_CHANGE));
    ESP_ERROR_CHECK(uart_driver_install(UART_NUM_1, 4096, 0, UART_BATCH_DEPTH, &uart_queue, ESP_INTR_FLAG_IRAM));
    uart_stamps = xQueueCreate(UART_BATCH_DEPTH, sizeof(uint64_t));
    assert(uart_stamps);
    ESP_ERROR_CHECK(uart_disable_rx_intr(UART_NUM_1));
    ESP_ERROR_CHECK(uart_set_rx_full_threshold(UART_NUM_1, UART_BATCH_THRESHOLD));
    ESP_ERROR_CHECK(uart_set_rx_timeout(UART_NUM_1, UART_IDLE_SYMBOLS));
    uart_set_select_notif_callback(UART_NUM_1, stamp_uart_rx);
    reset_uart_rx();
#if !P4_GNSS_UBX
    vTaskDelay(pdMS_TO_TICKS(200)); send_nmea("PCAS01,5");
    vTaskDelay(pdMS_TO_TICKS(150)); ESP_ERROR_CHECK(uart_set_baudrate(UART_NUM_1, 115200));
    reset_uart_rx();
    send_nmea("PCAS02,1000"); send_nmea("PCAS03,1,0,1,1,1,0,0,0,0,0,,,0,0");
#else
    vTaskDelay(pdMS_TO_TICKS(200));configure_ubx();
#endif
    assert(xTaskCreatePinnedToCore(gnss_task, "gnss", 8192, NULL, 12, NULL, xPortGetCoreID()) == pdPASS);
}
typedef struct { uint32_t address; uint64_t window_ns; unsigned count; bool used; } rate_entry_t;
static bool rate_ok(rate_entry_t *entries, uint32_t address, uint64_t now) {
    unsigned slot = 0;
    for (unsigned i = 0; i < 32; ++i) {
        if (entries[i].used && entries[i].address == address) { slot = i; goto found; }
        if (!entries[i].used || entries[i].window_ns < entries[slot].window_ns) slot = i;
    }
    entries[slot] = (rate_entry_t){.address = address, .window_ns = now, .used = true};
found:
    if (now - entries[slot].window_ns >= 1000000000ULL) { entries[slot].window_ns = now; entries[slot].count = 0; }
    return ++entries[slot].count <= 16;
}
static void ntp_process(p4_interleave_t *state,rate_entry_t *rates,int fd,
                        const uint8_t *request,size_t length,struct sockaddr_in *peer,
                        const p4_net_request_t *raw,uint64_t rx_software) {
    uint64_t now=now_ns();
    __atomic_add_fetch(&ntp_requests,1,__ATOMIC_RELAXED);
    if(!rate_ok(rates,peer->sin_addr.s_addr,now)){__atomic_add_fetch(&ntp_limited,1,__ATOMIC_RELAXED);return;}
    uint64_t rx=rx_software,rx_bound=0;
    bool hw_rx=raw&&p4_hwntp_map(raw->rx_mac_ns,&rx,&rx_bound);
    xSemaphoreTake(state_mutex,portMAX_DELAY);p4_clock_view_t view=p4_clock_view(&clock_state,now_ns());xSemaphoreGive(state_mutex);
    unsigned leap = p4_ptp_ntp_leap();
    if (leap == 3) view.sample.time.quality = SNTP_QUALITY_COARSE_GPS;
    uint8_t reply[48];p4_interleave_ticket_t ticket;
    if(!p4_interleave_prepare(state,peer->sin_addr.s_addr,request,length,&view,rx,rx_bound,hw_rx,reply,&ticket)){
        __atomic_add_fetch(&ntp_bad,1,__ATOMIC_RELAXED);return;
    }
    if (leap && leap < 3 && !(reply[0] & 0xc0)) reply[0] |= leap << 6;
    uint64_t mac_tx=0,tx=0,tx_bound=0;bool sent;
    if(raw)sent=p4_hwntp_send(raw,reply,&mac_tx)==ESP_OK;
    else sent=sendto(fd,reply,sizeof(reply),0,(struct sockaddr *)peer,sizeof(*peer))==sizeof(reply);
    if(!sent)__atomic_add_fetch(&ntp_errors,1,__ATOMIC_RELAXED);
    bool hw_tx=sent&&raw&&p4_hwntp_map(mac_tx,&tx,&tx_bound);
    xSemaphoreTake(state_mutex,portMAX_DELAY);view=p4_clock_view(&clock_state,now_ns());xSemaphoreGive(state_mutex);
    p4_interleave_finish(state,&ticket,&view,sent,hw_tx,tx,tx_bound);
    p4_hwntp_record(hw_rx,hw_tx,!hw_rx||(sent&&!hw_tx),raw&&sent&&(!mac_tx),state->basic,state->interleaved);
}
#if P4_NTP_BROADCAST
static void ntp_broadcast_send(int fd) {
    struct sockaddr_in destination = {.sin_family = AF_INET, .sin_port = htons(123)};
    xSemaphoreTake(state_mutex, portMAX_DELAY);
    if (!link_up || !ip_ready || !ntp_broadcast_destination) {
        xSemaphoreGive(state_mutex);
        return;
    }
    destination.sin_addr.s_addr = ntp_broadcast_destination;
    p4_clock_view_t clock = p4_clock_view(&clock_state, now_ns());
    xSemaphoreGive(state_mutex);

    uint8_t packet[48];
    unsigned leap = p4_ptp_ntp_leap();
    if (leap == 3 || !p4_broadcast_packet(&clock, packet)) return;
    if (leap && !(packet[0] & 0xc0)) packet[0] |= leap << 6;
    bool sent = sendto(fd, packet, sizeof(packet), MSG_DONTWAIT,
        (struct sockaddr *)&destination, sizeof(destination)) == sizeof(packet);
    if (sent) __atomic_add_fetch(&ntp_broadcast_sent, 1, __ATOMIC_RELAXED);
    else __atomic_add_fetch(&ntp_broadcast_errors, 1, __ATOMIC_RELAXED);
}
#endif

static void ntp_task(void *arg) {
    (void)arg;static rate_entry_t rates[32];static p4_interleave_t interleave;
    for(;;){
        int fd=socket(AF_INET,SOCK_DGRAM,IPPROTO_UDP);
        struct sockaddr_in local={.sin_family=AF_INET,.sin_port=htons(123),.sin_addr.s_addr=htonl(INADDR_ANY)};
        if(fd<0||bind(fd,(struct sockaddr *)&local,sizeof(local))!=0){
            if(fd>=0)close(fd);
            __atomic_add_fetch(&ntp_errors,1,__ATOMIC_RELAXED);vTaskDelay(pdMS_TO_TICKS(1000));continue;
        }
        struct timeval timeout={.tv_sec=1};
        if(setsockopt(fd,SOL_SOCKET,SO_RCVTIMEO,&timeout,sizeof(timeout))!=0){
            close(fd);__atomic_add_fetch(&ntp_errors,1,__ATOMIC_RELAXED);vTaskDelay(pdMS_TO_TICKS(1000));continue;
        }
#if P4_NTP_BROADCAST
        int enable_broadcast = 1;
        bool broadcast_ready = setsockopt(fd, SOL_SOCKET, SO_BROADCAST, &enable_broadcast,
            sizeof(enable_broadcast)) == 0;
        if (!broadcast_ready) __atomic_add_fetch(&ntp_broadcast_errors, 1, __ATOMIC_RELAXED);
        int64_t broadcast_due_us = esp_timer_get_time() + P4_BROADCAST_INTERVAL_S * 1000000LL;
#endif
        for(;;){
            p4_ota_heartbeat(P4_UPDATE_NTP_LIVE);p4_hwntp_refresh();
#if P4_NTP_BROADCAST
            int64_t now_us = esp_timer_get_time();
            if (broadcast_ready && now_us >= broadcast_due_us) {
                broadcast_due_us = now_us + P4_BROADCAST_INTERVAL_S * 1000000LL;
                ntp_broadcast_send(fd);
            }
#endif
            p4_net_request_t raw;
            if(p4_hwntp_receive(&raw)){
                struct sockaddr_in peer={.sin_family=AF_INET,.sin_port=htons(raw.peer_port)};
                memcpy(&peer.sin_addr.s_addr,raw.peer_ip,4);
                ntp_process(&interleave,rates,fd,raw.payload,raw.length,&peer,&raw,raw.rx_software_ns);
            }
            uint8_t request[513];struct sockaddr_in peer;socklen_t size=sizeof(peer);
            int flags=p4_hwntp_stats().enabled?MSG_DONTWAIT:0;
            int n=recvfrom(fd,request,sizeof(request),flags,(struct sockaddr *)&peer,&size);
            if(n<0&&(errno==EAGAIN||errno==EWOULDBLOCK||errno==EINTR))continue;
            if(n<0)break;
            ntp_process(&interleave,rates,fd,request,(size_t)n,&peer,NULL,now_ns());
        }
        close(fd);__atomic_add_fetch(&ntp_errors,1,__ATOMIC_RELAXED);
    }
}
static esp_err_t page_handler(httpd_req_t *req) {
    __atomic_add_fetch(&http_requests, 1, __ATOMIC_RELAXED);
    httpd_resp_set_type(req, "text/html; charset=utf-8");
    esp_err_t result = httpd_resp_sendstr(req, dashboard);
    if (result != ESP_OK) __atomic_add_fetch(&http_errors, 1, __ATOMIC_RELAXED);
    return result;
}
static void format_time(int64_t epoch, char *out, size_t n) {
    time_t t = (time_t)epoch; struct tm value;
    if (gmtime_r(&t, &value)) strftime(out, n, "%Y-%m-%dT%H:%M:%S", &value);
    else if (n) out[0] = 0;
}
static int build_health_body_unlocked(char *body,size_t capacity) {
    p4_net_stats_t net=p4_hwntp_stats();
    uint64_t now; p4_sample_t sample; p4_gnss_t gps;
    uint64_t faults, rejects, position_age, message_age, association_rejected;
    uint64_t association_order_rejected, association_latency_rejected, association_stale_pps;bool nav_fresh; uint32_t period, samples; bool link, ready, configured;
    uint32_t association_latency,association_window,association_samples;
    p4_gnss_diagnostics_t diagnostics;ubx_nav_sat_summary_t satellites;
    p4_stability_status_t stability;
    p4_phase_t phase;
    unsigned regression_count, regression_prunes;
    double regression_rate_sigma_ppb, regression_residual_sigma_ns;
    bool regression_ready, frequency_seeded;
    uint64_t raw_edge,sequence;uint32_t last_interval,pulse_applied,pulse_rejected,pulse_unavailable;
    int32_t pulse_correction;bool pulse_active;
    uint32_t frequency_period;int64_t frequency_innovation;
    struct {
        bool present,osf,calendar,sqw,qualified,signal_present,signal_qualified;
        int aging;double temperature,hz;uint32_t errors,writes,write_errors,phase_samples,capture_faults;
        uint64_t holdover_error,holdover_age,phase_jitter,frequency_duration,capture_bound;
        int64_t phase_offset;double frequency_ppm,frequency_uncertainty;
        bool frequency_valid,phase_qualified,aging_pending,aging_failed;
        uint32_t phase_rejected,signal_samples,aging_adjustments,aging_failures;
    } rtc;
    p4_rtc_trim_status_t trim_test;
    char ip[16];
    xSemaphoreTake(state_mutex, portMAX_DELAY);
    now=now_ns(); /* A PPS published while waiting for the lock cannot be in the future. */
    sample = p4_clock_sample(&clock_state, now); gps = gnss_state;
    faults = clock_state.capture_faults; rejects = clock_state.rejected;
    period = clock_state.period_ns; samples = clock_state.samples;
    stability=p4_stability_status(&clock_state.stability);
    phase=clock_state.phase;
    regression_ready=sample.locked && clock_state.regression.ready;
    frequency_seeded=clock_state.frequency_seeded;
    regression_count=clock_state.regression.count;
    regression_prunes=clock_state.regression.prunes;
    regression_rate_sigma_ppb=clock_state.regression.rate_sigma_ppb;
    regression_residual_sigma_ns=clock_state.regression.residual_sigma_ns;
    raw_edge=clock_state.raw_edge_ns;sequence=clock_state.pps_sequence;last_interval=clock_state.last_interval_ns;
    pulse_applied=clock_state.pulse.applied;pulse_rejected=clock_state.pulse.rejected;
    pulse_unavailable=clock_state.pulse.unavailable;
    pulse_correction=clock_state.pulse.applied_ns;pulse_active=clock_state.pulse.active && sample.locked;
    frequency_period=clock_state.frequency_period_ns;
    frequency_innovation=clock_state.innovation_ns;
    p4_servo_statistics_t servo_statistics=p4_clock_servo_statistics(&clock_state);
    association_latency=clock_state.association_latency_ns;association_window=clock_state.association_window_ns;
    association_samples=clock_state.association_samples;association_rejected=clock_state.association_rejected;
    association_order_rejected=clock_state.association_order_rejected;
    association_latency_rejected=clock_state.association_latency_rejected;
    association_stale_pps=clock_state.association_stale_pps;
    message_age=clock_state.message_ns && now>=clock_state.message_ns ? (now-clock_state.message_ns)/1000000ULL : UINT64_MAX;
    diagnostics=gnss_diagnostics;
    position_age = now >= position_ns ? now - position_ns : UINT64_MAX;
    nav_fresh=timing_edge_fresh(now,navigation_ns,3000000000ULL);
    link = link_up; ready = ip_ready; memcpy(ip, ip_address, sizeof(ip));
    configured = receiver_configured;
    const p4_rtc_t *r=&clock_state.rtc;
    rtc.present=r->present;rtc.osf=r->osf;rtc.calendar=r->calendar_valid;
    rtc.sqw=false;rtc.qualified=p4_rtc_qualified(r,now) &&
        (!clock_state.holdover.active || sample.time.quality==SNTP_QUALITY_RTC_SQW);
    rtc.signal_present=timing_edge_fresh(now,r->signal.last_ns,2500000000ULL);
    rtc.signal_qualified=rtc.signal_present && r->signal.valid;
    rtc.aging=r->aging;rtc.temperature=r->temperature;
    rtc.aging_pending=r->aging_pending;rtc.aging_failed=r->aging_failed;
    rtc.aging_adjustments=r->aging_adjustments;rtc.aging_failures=r->aging_failures;
    rtc.hz=rtc.signal_present && r->signal.samples ? 32768.0*(1.0+r->signal.frequency_error_ppm/1e6) : 0;
    rtc.errors=r->i2c_errors;rtc.writes=r->writes;rtc.write_errors=r->write_errors;
    rtc.phase_samples=r->alignment.sample_count;rtc.capture_faults=r->capture_faults;
    rtc.holdover_age=clock_state.holdover.active && now>=r->reference_ns ? (now-r->reference_ns)/1000000000ULL : 0;
    rtc.holdover_error=clock_state.holdover.active ? rtc_holdover_error_ns(&clock_state.holdover,now) : 0;
    rtc.frequency_ppm=r->signal.valid ? r->signal.frequency_error_ppm : 0;
    rtc.phase_offset=r->fraction_ns;rtc.phase_jitter=r->alignment.jitter_ns;rtc.capture_bound=r->capture_bound_ns;
    rtc.phase_rejected=r->alignment.reject_count;rtc.phase_qualified=r->epoch_valid;
    rtc.frequency_valid=r->signal.valid;rtc.frequency_uncertainty=r->signal.uncertainty_ppm;
    rtc.frequency_duration=(uint64_t)r->signal.samples*64;rtc.signal_samples=r->signal.samples;
    trim_test=p4_rtc_trim_status(r,sample.locked,now);
    xSemaphoreGive(state_mutex);
    bool satellite_valid=diagnostics.satellite_valid && timing_edge_fresh(now,diagnostics.satellite_ns,10000000000ULL);
    bool satellite_used_valid=satellite_valid;
    satellites=diagnostics.satellites;
    if (!P4_GNSS_UBX) satellite_valid=p4_gnss_gsv_summary(&diagnostics,now,&satellites);
    bool constellation_valid=satellite_valid && (P4_GNSS_UBX ||
        !timing_edge_fresh(now,diagnostics.gsv[5].updated_ns,10000000000ULL));
    bool nav_pvt_fresh = P4_GNSS_UBX && timing_edge_fresh(now, diagnostics.nav_pvt_ns, 3000000000ULL);
    char nav_pvt_fix_type[5] = "null";
    if (nav_pvt_fresh) snprintf(nav_pvt_fix_type, sizeof(nav_pvt_fix_type), "%u", (unsigned)diagnostics.nav_pvt_fix_type);
    bool dop_valid=diagnostics.dop_valid && timing_edge_fresh(now,diagnostics.dop_ns,3000000000ULL);
    bool hdop_valid=dop_valid && diagnostics.hdop_valid;
    bool vdop_valid=hdop_valid;
    bool tdop_valid=false;
    double tdop=0;
    /* Geometry is useful for diagnosing an invalid position too. */
    if (P4_GNSS_UBX && timing_edge_fresh(now, diagnostics.nav_dop_ns, P4_NAV_DOP_FRESH_NS)) {
        const ubx_nav_dop_t *dop=&diagnostics.nav_dop;
        if (dop->pdop_100) {
            diagnostics.pdop=dop->pdop_100/100.0;
            dop_valid=true;
        }
        hdop_valid=dop->hdop_100>0;
        vdop_valid=dop->vdop_100>0;
        tdop_valid=dop->tdop_100>0;
        diagnostics.hdop=dop->hdop_100/100.0;
        diagnostics.vdop=dop->vdop_100/100.0;
        tdop=dop->tdop_100/100.0;
    }
    bool pulse_valid=diagnostics.pulse_valid && timing_edge_fresh(now,diagnostics.pulse_ns,3000000000ULL);
    const char *pulse_state=!P4_GNSS_UBX?"NOT_APPLICABLE":pulse_active?"APPLIED":
        !pulse_valid?"NO_DATA":(diagnostics.pulse.flags&16)?"RECEIVER_INVALID":
        (diagnostics.pulse.flags&32)?"PULSE_UNLOCKED":(diagnostics.pulse.flags&3)!=3?"NON_UTC":"WAITING_FOR_MATCH";
    /* All geographic/rule lookup is presentation-only and outside the timing
     * mutex. The const tables stay in flash; no update client exists. */
    /* Status formatting owns this presentation-only last location. A UART outage must
     * not switch the local-time display to UTC during RTC holdover. */
    static timezone_id_t last_zone = TIMEZONE_ID_UTC;
    timezone_id_t zone = last_zone; int32_t offset = 0; bool dst = false;
    bool located = gps.position_valid && position_age < 10000000000ULL;
    if (located) {
        zone = timezone_from_coordinates((int32_t)llround(gps.latitude * 1e7), (int32_t)llround(gps.longitude * 1e7));
        last_zone = zone;
    }
    bool rules = sample.time.valid && timezone_get_offset(zone, sample.time.unix_sec, &offset, &dst);
    char utc[32] = "", local[32] = "", uncertainty[40], unix_s[40];
    if (sample.time.valid) {
        format_time(sample.time.unix_sec, utc, sizeof(utc));
        if (rules) format_time(sample.time.unix_sec + offset, local, sizeof(local));
        snprintf(unix_s, sizeof(unix_s), "%lld", (long long)sample.time.unix_sec);
    } else strcpy(unix_s, "null");
    if (sample.time.valid && timing_stratum(sample.time.quality)<16) snprintf(uncertainty, sizeof(uncertainty), "%.3f", sample.uncertainty.total_ns / 1000.0);
    else strcpy(uncertainty, "null");
    int n=snprintf(body, capacity,
        "{\"version\":\"%s\",\"device\":\"ESP32-P4 Ethernet NTP server\",\"gnss\":\"%s\",\"receiver_configured\":%s,"
        "\"unix\":%s,\"utc\":%s%s%s,\"local_time\":%s%s%s,\"clock_state\":\"%s\",\"synced\":%s,"
        "\"sntp_stratum\":%u,\"sntp_refid\":\"%s\",\"clock_uncertainty_us\":%s,"
        "\"pps\":%s,\"fix\":%s,\"sats\":%u,\"pps_period_ns\":%u,\"pps_samples\":%u,"
        "\"pps_capture_faults\":%llu,\"pps_rejected\":%llu,\"queue_drops\":%u,\"uart_errors\":%u,"
        "\"ethernet_link\":%s,\"ip_ready\":%s,\"ip\":\"%s\",\"uptime_s\":%llu,"
        "\"ntp_requests\":%u,\"ntp_malformed\":%u,\"ntp_rate_limited\":%u,\"ntp_send_errors\":%u,\"http_requests\":%u,\"http_errors\":%u,"
        "\"timezone_name\":\"%s\",\"timezone_lookup_valid\":%s,\"timezone_data_version\":\"%s\","
        "\"timezone_boundary_version\":\"%s\",\"timezone_data_start_year\":%d,\"timezone_data_end_year\":%d,"
        "\"timezone_offset_seconds\":%ld,\"timezone_is_dst\":%s,\"timezone_rules_out_of_range\":%s,"
        "\"pps_gpio\":%d,\"gps_rx_gpio\":%d,\"gps_tx_gpio\":%d,\"capture_tick_ns\":%u,\"capture_map_bound_ns\":%llu,"
        "\"gps_baud\":%u,\"rtc_present\":%s,\"rtc_osf\":%s,\"rtc_calendar_valid\":%s,"
        "\"rtc_sqw_present\":%s,\"rtc_qualified\":%s,\"rtc_phase_samples\":%u,\"rtc_capture_faults\":%u,"
        "\"rtc_aging\":%d,\"rtc_temperature_c\":%.2f,\"rtc_i2c_errors\":%u,\"rtc_calendar_writes\":%u,\"rtc_write_errors\":%u,"
        "\"rtc_32k_present\":%s,\"rtc_32k_qualified\":%s,\"rtc_32k_hz\":%.6f,"
        "\"rtc_frequency_error_ppm\":%.6f,\"holdover_age_s\":%llu,\"holdover_error_ns\":%llu,"
        "\"rtc_sda_gpio\":%d,\"rtc_scl_gpio\":%d,\"rtc_sqw_gpio\":%d,\"rtc_32k_gpio\":%d,"
        "\"uart_rx_bytes\":%u,\"gnss_frames\":%u,\"gnss_utc_messages\":%u,\"gnss_timeutc_accepted\":%u,\"gps_config_attempts\":%u,"
        "\"gps_config_acks\":%u,\"gps_config_nacks\":%u,\"pps_edges\":%u,\"pps_pin_level\":%d,\"gnss_ubx_frames\":%u,\"gnss_nmea_frames\":%u,"
        "\"ntp_hw_supported\":%s,\"ntp_hw_enabled\":%s,\"ntp_clock_map_valid\":%s,\"ntp_clock_map_bound_ns\":%llu,"
        "\"ntp_hw_rx\":%u,\"ntp_hw_tx\":%u,\"ntp_basic\":%u,\"ntp_interleaved\":%u,"
        "\"ntp_timestamp_fallbacks\":%u,\"ntp_timestamp_faults\":%u,\"ntp_raw_queue_drops\":%u,",
        esp_app_get_description()->version,P4_GNSS_UBX ? "UBX" : "L76K", configured ? "true" : "false", unix_s,
        sample.time.valid ? "\"" : "", sample.time.valid ? utc : "null", sample.time.valid ? "\"" : "",
        rules ? "\"" : "", rules ? local : "null", rules ? "\"" : "",
        sample.locked ? "LOCKED" : sample.time.quality==SNTP_QUALITY_RTC_SQW ? "HOLDOVER" : sample.pps_present ? "ACQUIRING" : "UNSYNCED",
        timing_stratum(sample.time.quality)<16 ? "true" : "false",
        (unsigned)timing_stratum(sample.time.quality),timing_refid(sample.time.quality),uncertainty,
        sample.pps_present ? "true" : "false", gps.fix && nav_fresh ? "true" : "false", gps.satellites, (unsigned)period, (unsigned)samples,
        (unsigned long long)faults, (unsigned long long)rejects, (unsigned)__atomic_load_n(&queue_drops, __ATOMIC_RELAXED),
        (unsigned)__atomic_load_n(&uart_errors, __ATOMIC_RELAXED), link ? "true" : "false", ready ? "true" : "false", ip,
        (unsigned long long)(now / 1000000000ULL), (unsigned)__atomic_load_n(&ntp_requests, __ATOMIC_RELAXED),
        (unsigned)__atomic_load_n(&ntp_bad, __ATOMIC_RELAXED), (unsigned)__atomic_load_n(&ntp_limited, __ATOMIC_RELAXED),
        (unsigned)__atomic_load_n(&ntp_errors, __ATOMIC_RELAXED), (unsigned)__atomic_load_n(&http_requests, __ATOMIC_RELAXED),
        (unsigned)__atomic_load_n(&http_errors, __ATOMIC_RELAXED),
        timezone_name(zone), located ? "true" : "false", TZDB_VERSION, TZ_BOUNDARY_VERSION,
        TZ_DATA_START_YEAR, TZ_DATA_END_YEAR, (long)offset, dst ? "true" : "false",
        sample.time.valid && !rules ? "true" : "false", P4_GPS_PPS, P4_GPS_RX, P4_GPS_TX,
        P4_TICK_NS, (unsigned long long)origin_bound_ns,
        P4_GNSS_UBX ? P4_UBX_BAUD : 115200u,
        rtc.present?"true":"false",rtc.osf?"true":"false",rtc.calendar?"true":"false",
        rtc.sqw?"true":"false",rtc.qualified?"true":"false",(unsigned)rtc.phase_samples,(unsigned)rtc.capture_faults,
        rtc.aging,rtc.temperature,(unsigned)rtc.errors,(unsigned)rtc.writes,(unsigned)rtc.write_errors,
        rtc.signal_present?"true":"false",rtc.signal_qualified?"true":"false",rtc.hz,
        rtc.frequency_ppm,(unsigned long long)rtc.holdover_age,(unsigned long long)rtc.holdover_error,
        P4_RTC_SDA,P4_RTC_SCL,P4_RTC_SQW,P4_RTC_32K,
        (unsigned)__atomic_load_n(&uart_rx_bytes,__ATOMIC_RELAXED),(unsigned)__atomic_load_n(&gnss_frames,__ATOMIC_RELAXED),
        (unsigned)__atomic_load_n(&gnss_utc_messages,__ATOMIC_RELAXED),(unsigned)diagnostics.timeutc_accepted,
        (unsigned)__atomic_load_n(&config_attempts,__ATOMIC_RELAXED),
        (unsigned)__atomic_load_n(&config_acks,__ATOMIC_RELAXED),(unsigned)__atomic_load_n(&config_nacks,__ATOMIC_RELAXED),
        (unsigned)__atomic_load_n(&pps_edges,__ATOMIC_RELAXED),gpio_get_level(P4_GPS_PPS),
        (unsigned)__atomic_load_n(&gnss_ubx_frames,__ATOMIC_RELAXED),
        (unsigned)__atomic_load_n(&gnss_nmea_frames,__ATOMIC_RELAXED),
        net.supported?"true":"false",net.enabled?"true":"false",net.map_valid?"true":"false",(unsigned long long)net.map_bound_ns,
        (unsigned)net.hw_rx,(unsigned)net.hw_tx,(unsigned)net.basic,(unsigned)net.interleaved,(unsigned)net.fallbacks,(unsigned)net.faults,(unsigned)net.queue_drops);
    if(n<0 || (size_t)n>=capacity)return n;
    char adev[4][32];
    for(unsigned i=0;i<4;++i) {
        if(stability.valid_mask&(1u<<i))snprintf(adev[i],sizeof(adev[i]),"%.6f",stability.adev_ppb[i]);
        else strcpy(adev[i],"null");
    }
    const char *frequency_source = sample.locked ?
        (regression_ready ? "REGRESSION" : frequency_seeded ? "RETAINED_RATE" : "PPS_ACQUIRING") :
        sample.time.quality == SNTP_QUALITY_RTC_SQW ? "RTC_HOLDOVER" : "UNQUALIFIED";
    char rate_sigma[32]="null", fit_sigma[32]="null";
    if (regression_ready) {
        snprintf(rate_sigma,sizeof(rate_sigma),"%.3f",regression_rate_sigma_ppb);
        snprintf(fit_sigma,sizeof(fit_sigma),"%.3f",regression_residual_sigma_ns);
    }
    int phase_metrics=snprintf(body+n,capacity-(size_t)n,
        "\"pps_phase_active\":%s,\"pps_phase_residual_ns\":%lld,\"pps_phase_displacement_ns\":%lld,"
        "\"pps_phase_frequency_trim_ppb\":%.3f,\"pps_phase_samples\":%u,\"pps_phase_rejected\":%u,"
        "\"pps_phase_reacquisitions\":%u,\"pps_phase_resets\":%u,",
        sample.locked&&phase.active?"true":"false",(long long)phase.residual_ns,(long long)phase.displacement_ns,
        phase.integral_ns,(unsigned)phase.samples,(unsigned)phase.rejected,(unsigned)phase.reacquisitions,(unsigned)phase.resets);
    if(phase_metrics<0)return phase_metrics;
    n+=phase_metrics;if((size_t)n>=capacity)return n;
    int metrics=snprintf(body+n,capacity-(size_t)n,
        "\"stability_tau_s\":[1,10,100,1000],\"stability_adev_ppb\":[%s,%s,%s,%s],"
        "\"stability_terms\":[%u,%u,%u,%u],\"stability_window_s\":%u,\"stability_observed_s\":%llu,"
        "\"stability_resets\":%u,\"stability_reference\":\"LOCAL_TIMER_VS_GPS_PPS\","
        "\"frequency_source\":\"%s\",\"regression_ready\":%s,\"regression_fit_samples\":%u,\"regression_prunes\":%u,"
        "\"regression_rate_sigma_ppb\":%s,\"regression_residual_sigma_ns\":%s,",
        adev[0],adev[1],adev[2],adev[3],
        (unsigned)stability.terms[0],(unsigned)stability.terms[1],(unsigned)stability.terms[2],(unsigned)stability.terms[3],
        (unsigned)stability.window_s,(unsigned long long)stability.observed_s,(unsigned)stability.resets,
        frequency_source,regression_ready?"true":"false",regression_count,regression_prunes,rate_sigma,fit_sigma);
    if(metrics<0)return metrics;
    n+=metrics;if((size_t)n>=capacity)return n;
    int added=snprintf(body+n,capacity-(size_t)n,
        "\"pps_raw_edge_ns\":%llu,\"pps_sequence\":%llu,\"pps_last_interval_ns\":%u,"
        "\"pps_qerr_active\":%s,\"pps_qerr_correction_ns\":%ld,\"pps_qerr_applied\":%u,\"pps_qerr_rejected\":%u,"
        "\"ntp_map_samples\":%u,\"ntp_map_rejected\":%u,\"ntp_map_resets\":%u,\"ntp_map_residual_ns\":%.3f,"
        "\"pps_qerr_state\":\"%s\",\"pps_qerr_unavailable\":%u,"
        "\"rtc_counter_read_errors\":%u,\"rtc_counter_bound_rejections\":%u,\"rtc_counter_queue_overflows\":%u,"
        "\"rtc_counter_max_lag_cycles\":%u,\"rtc_counter_compensated_reports\":%u,\"rtc_counter_irq_priority\":3,",
        (unsigned long long)raw_edge,(unsigned long long)sequence,(unsigned)last_interval,
        pulse_active?"true":"false",(long)pulse_correction,(unsigned)pulse_applied,(unsigned)pulse_rejected,
        (unsigned)net.map_samples,(unsigned)net.map_rejected,(unsigned)net.map_resets,net.map_residual_ns,
        pulse_state,(unsigned)pulse_unavailable,
        (unsigned)__atomic_load_n(&signal_read_errors,__ATOMIC_RELAXED),
        (unsigned)__atomic_load_n(&signal_bound_errors,__ATOMIC_RELAXED),
        (unsigned)__atomic_load_n(&signal_queue_errors,__ATOMIC_RELAXED),
        (unsigned)__atomic_load_n(&signal_lag_max,__ATOMIC_RELAXED),
        (unsigned)__atomic_load_n(&signal_compensated,__ATOMIC_RELAXED));
    if(added<0)return added;
    n+=added;if((size_t)n>=capacity)return n;
    int extra=snprintf(body+n,capacity-(size_t)n,
        "\"gnss_message_age_ms\":%lld,\"gnss_latency_us\":%u,\"gnss_association_window_us\":%u,"
        "\"gnss_order_rejected\":%" PRIu64 ",\"gnss_latency_rejected\":%" PRIu64 ","
        "\"gnss_stale_label_pps\":%" PRIu64 ",\"uart_timestamp_faults\":%u,"
        "\"gnss_association_samples\":%u,\"gnss_association_rejected\":%llu,\"gnss_association_learned\":%s,"
        "\"position_valid\":%s,\"latitude\":%.7f,\"longitude\":%.7f,\"dop_valid\":%s,\"hdop_valid\":%s,\"pdop\":%.2f,\"hdop\":%.2f,\"vdop\":%.2f,"
        "\"vdop_valid\":%s,\"tdop_valid\":%s,\"tdop\":%.2f,"
        "\"satellite_details_valid\":%s,\"satellite_used_valid\":%s,\"satellite_constellations_valid\":%s,\"satellites_visible\":%u,\"satellites_used\":%u,"
        "\"gps_visible\":%u,\"gps_used\":%u,\"galileo_visible\":%u,\"galileo_used\":%u,\"beidou_visible\":%u,\"beidou_used\":%u,"
        "\"glonass_visible\":%u,\"glonass_used\":%u,\"qzss_visible\":%u,\"qzss_used\":%u,\"sbas_visible\":%u,\"sbas_used\":%u,"
        "\"nav_pvt_fix_type\":%s,\"nav_pvt_fix_ok\":%s,"
        "\"ubx_nav_sat_messages\":%u,\"ubx_tim_tp_messages\":%u,\"nmea_gsa_messages\":%u,\"nmea_gsv_messages\":%u,"
        "\"tim_tp_valid\":%s,\"tim_tp_tow_ms\":%u,\"tim_tp_week\":%u,\"tim_tp_qerr_ps\":%ld,\"tim_tp_flags\":%u,\"tim_tp_ref_info\":%u,"
        "\"rtc_phase_qualified\":%s,\"rtc_phase_offset_ns\":%lld,\"rtc_phase_jitter_ns\":%llu,\"rtc_phase_rejected\":%u,"
        "\"rtc_frequency_valid\":%s,\"rtc_frequency_uncertainty_ppm\":%.6f,\"rtc_observed_s\":%llu,\"rtc_32k_samples\":%u,\"rtc_aging_enabled\":true,"
        "\"uncertainty_capture_ns\":%llu,\"uncertainty_phase_ns\":%llu,\"uncertainty_growth_ns\":%llu,"
        "\"uncertainty_margin_ns\":%llu,\"uncertainty_slew_ns\":%llu,\"uncertainty_total_ns\":%llu,\"uncertainty_frequency_ppm\":%.6f,"
        "\"pps_placement_valid\":false,\"uart_fifo_overflows\":%u,\"uart_buffer_overflows\":%u,\"uart_frame_errors\":%u,\"uart_parity_errors\":%u,"
        "\"frequency_period_ns\":%u,\"frequency_innovation_ns\":%lld,"
        "\"pps_interval_median_ns\":%u,\"pps_interval_mad_ns\":%u,\"pps_interval_outlier_threshold_ns\":%llu,"
        "\"rtc_sqw_edges\":%u,\"rtc_sqw_pin_level\":%d,\"rtc_sqw_queue_drops\":%u,\"rtc_input\":\"32KHZ\",\"rtc_32k_reports\":%u,\"rtc_32k_queue_drops\":%u,\"rtc_32k_pin_level\":%d,\"rtc_32k_epoch_valid\":%s,\"rtc_32k_alignment_samples\":%u,\"rtc_32k_capture_bound_ns\":%llu,\"rtc_32k_epoch_fraction_ns\":%lld}",
        message_age==UINT64_MAX ? -1LL : (long long)message_age,(unsigned)(association_latency/1000),(unsigned)(association_window/1000),
        association_order_rejected, association_latency_rejected, association_stale_pps,
        (unsigned)__atomic_load_n(&uart_stamp_faults,__ATOMIC_RELAXED),
        (unsigned)association_samples,(unsigned long long)association_rejected,association_samples>=8?"true":"false",
        located?"true":"false",gps.latitude,gps.longitude,dop_valid?"true":"false",hdop_valid?"true":"false",
        diagnostics.pdop,diagnostics.hdop,diagnostics.vdop,
        vdop_valid?"true":"false",tdop_valid?"true":"false",tdop,
        satellite_valid?"true":"false",satellite_used_valid?"true":"false",constellation_valid?"true":"false",satellites.total,satellites.used,
        satellites.gps_total,satellites.gps_used,satellites.galileo_total,satellites.galileo_used,satellites.beidou_total,satellites.beidou_used,
        satellites.glonass_total,satellites.glonass_used,satellites.qzss_total,satellites.qzss_used,satellites.sbas_total,satellites.sbas_used,
        nav_pvt_fix_type, nav_pvt_fresh ? (diagnostics.nav_pvt_fix_ok ? "true" : "false") : "null",
        (unsigned)diagnostics.nav_sat_messages,(unsigned)diagnostics.tim_tp_messages,(unsigned)diagnostics.gsa_messages,(unsigned)diagnostics.gsv_messages,
        pulse_valid?"true":"false",(unsigned)diagnostics.pulse.tow_ms,diagnostics.pulse.week,(long)diagnostics.pulse.q_err,diagnostics.pulse.flags,diagnostics.pulse.ref_info,
        "false",0LL,(unsigned long long)rtc.phase_jitter,(unsigned)rtc.phase_rejected,
        rtc.frequency_valid?"true":"false",rtc.frequency_uncertainty,(unsigned long long)rtc.frequency_duration,(unsigned)rtc.signal_samples,
        (unsigned long long)sample.uncertainty.capture_ns,(unsigned long long)sample.uncertainty.phase_ns,
        (unsigned long long)sample.uncertainty.growth_ns,(unsigned long long)sample.uncertainty.margin_ns,
        (unsigned long long)sample.uncertainty.slew_ns,(unsigned long long)sample.uncertainty.total_ns,sample.uncertainty.frequency_uncertainty_ppm,
        (unsigned)__atomic_load_n(&uart_fifo_overflows,__ATOMIC_RELAXED),(unsigned)__atomic_load_n(&uart_buffer_overflows,__ATOMIC_RELAXED),
        (unsigned)__atomic_load_n(&uart_frame_errors,__ATOMIC_RELAXED),(unsigned)__atomic_load_n(&uart_parity_errors,__ATOMIC_RELAXED),
        (unsigned)frequency_period,(long long)frequency_innovation,
        (unsigned)servo_statistics.median_ns,(unsigned)servo_statistics.mad_ns,
        (unsigned long long)servo_statistics.threshold_ns,
        0u,-1,0u,(unsigned)__atomic_load_n(&signal_reports,__ATOMIC_RELAXED),
        (unsigned)__atomic_load_n(&signal_drops,__ATOMIC_RELAXED),gpio_get_level(P4_RTC_32K),rtc.phase_qualified?"true":"false",(unsigned)rtc.phase_samples,
        (unsigned long long)rtc.capture_bound,(long long)rtc.phase_offset);
    if (extra < 0) return extra;
    n += extra;
    if ((size_t)n >= capacity) return n;
    char trim_ppm[24]="null", trim_uncertainty[24]="null";
    if (trim_test.estimate_valid) {
        snprintf(trim_ppm,sizeof(trim_ppm),"%.6f",trim_test.frequency_ppm);
        snprintf(trim_uncertainty,sizeof(trim_uncertainty),"%.6f",trim_test.uncertainty_ppm);
    }
    --n;
    extra=snprintf(body+n,capacity-(size_t)n,
        ",\"rtc_trim_test_samples\":%u,\"rtc_trim_test_observed_s\":%llu,\"rtc_trim_test_fit_span_s\":%llu,"
        "\"rtc_trim_test_ppm\":%s,\"rtc_trim_test_uncertainty_ppm\":%s,\"rtc_trim_test_ready\":%s,"
        "\"rtc_trim_test_candidate_delta\":%d,\"rtc_aging_pending\":%s,\"rtc_aging_failed\":%s,"
        "\"rtc_aging_adjustments\":%u,\"rtc_aging_failures\":%u}",
        (unsigned)trim_test.samples,(unsigned long long)trim_test.observed_s,(unsigned long long)trim_test.fit_span_s,
        trim_ppm,trim_uncertainty,trim_test.ready?"true":"false",trim_test.candidate_delta,
        rtc.aging_pending?"true":"false",rtc.aging_failed?"true":"false",
        (unsigned)rtc.aging_adjustments,(unsigned)rtc.aging_failures);
    if (extra<0) return extra;
    n+=extra;
#if P4_NTP_BROADCAST
    if ((size_t)n >= capacity) return n;
    /* Replace the final brace and append counters only on enabled builds. */
    --n;
    extra = snprintf(body+n, capacity-(size_t)n,
        ",\"ntp_broadcast_sent\":%u,\"ntp_broadcast_errors\":%u}",
        (unsigned)__atomic_load_n(&ntp_broadcast_sent, __ATOMIC_RELAXED),
        (unsigned)__atomic_load_n(&ntp_broadcast_errors, __ATOMIC_RELAXED));
    if (extra < 0) return extra;
    n += extra;
#endif
    return n;
}
static int build_health_body(char *body,size_t capacity) {
    xSemaphoreTake(status_mutex,portMAX_DELAY);
    int n=build_health_body_unlocked(body,capacity);
    xSemaphoreGive(status_mutex);return n;
}
static esp_err_t health_handler(httpd_req_t *req) {
    __atomic_add_fetch(&http_requests,1,__ATOMIC_RELAXED);
    static char body[8192];int n=build_health_body(body,sizeof(body));
    if (n < 0 || n >= (int)sizeof(body)) return httpd_resp_send_err(req, HTTPD_500_INTERNAL_SERVER_ERROR, "Health response too large");
    httpd_resp_set_type(req, "application/json"); httpd_resp_set_hdr(req, "Cache-Control", "no-store");
    esp_err_t result = httpd_resp_send(req, body, n);
    if (result != ESP_OK) __atomic_add_fetch(&http_errors, 1, __ATOMIC_RELAXED);
    return result;
}

static p4_history_t *timing_history;
static bool timing_history_psram;
static SemaphoreHandle_t history_mutex;

static void history_task(void *arg) {
    (void)arg;
    TickType_t wake = xTaskGetTickCount();
    for (;;) {
        vTaskDelayUntil(&wake, pdMS_TO_TICKS(1000));
        if (xSemaphoreTake(state_mutex, 0) != pdTRUE) continue;
        uint64_t now = now_ns();
        const p4_clock_t *clock = &clock_state;
        bool gps = clock->trusted_ns && timing_edge_fresh(now, clock->trusted_raw_ns, 2500000000ULL)
            && timing_edge_fresh(now, clock->message_ns, 3000000000ULL);
        bool rtc = p4_rtc_qualified(&clock->rtc, now);
        bool phase_valid = gps && clock->phase.active;
        uint64_t phase_ns = ntp_abs_ns(clock->phase.residual_ns);
        uint64_t age_ms = clock->message_ns && now >= clock->message_ns
            ? (now - clock->message_ns) / 1000000 : UINT32_MAX;
        p4_history_events_t events = {
            .phase_resets = clock->phase.resets,
            .stability_resets = clock->stability.resets,
            .reference_changes = clock->generation,
            .capture_faults = (uint32_t)(clock->capture_faults + clock->rtc.capture_faults),
        };
        xSemaphoreGive(state_mutex);
        uint32_t second = (uint32_t)(esp_timer_get_time() / 1000000);
        xSemaphoreTake(history_mutex, portMAX_DELAY);
        p4_history_observe(timing_history, second, gps, rtc, phase_valid,
            phase_ns < UINT32_MAX ? (uint32_t)phase_ns : UINT32_MAX,
            age_ms < UINT32_MAX ? (uint32_t)age_ms : UINT32_MAX, events);
        xSemaphoreGive(history_mutex);
    }
}

static esp_err_t history_handler(httpd_req_t *req) {
    __atomic_add_fetch(&http_requests, 1, __ATOMIC_RELAXED);
    uint32_t before = UINT32_MAX;
    if (httpd_req_get_url_query_len(req)) {
        char query[32], cursor[12], *end;
        if (httpd_req_get_url_query_str(req, query, sizeof(query)) != ESP_OK
            || httpd_query_key_value(query, "before", cursor, sizeof(cursor)) != ESP_OK
            || cursor[0] < '0' || cursor[0] > '9')
            return httpd_resp_send_err(req, HTTPD_400_BAD_REQUEST, "Invalid history cursor");
        errno = 0;
        unsigned long value = strtoul(cursor, &end, 10);
        if (errno || *end || value >= UINT32_MAX)
            return httpd_resp_send_err(req, HTTPD_400_BAD_REQUEST, "Invalid history cursor");
        before = (uint32_t)value;
    }

    p4_history_minute_t page[P4_HISTORY_PAGE];
    size_t count = 0;
    uint32_t next = 0;
    if (timing_history) {
        xSemaphoreTake(history_mutex, portMAX_DELAY);
        next = p4_history_page(timing_history, before, page, &count);
        xSemaphoreGive(history_mutex);
    }

    static char body[3072];
    unsigned caps = MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT;
    int length = snprintf(body, sizeof(body),
        "{\"next_before\":%u,\"retention_minutes\":%u,\"history_memory\":\"%s\","
        "\"psram_total_bytes\":%zu,\"psram_free_bytes\":%zu,"
        "\"heap_free_bytes\":%zu,\"heap_min_free_bytes\":%zu,\"heap_largest_block_bytes\":%zu,"
        "\"columns\":[\"uptime_min\",\"samples\",\"gps_samples\",\"rtc_available_samples\","
        "\"phase_samples\",\"peak_phase_ns\",\"max_message_age_ms\","
        "\"phase_reset_calls\",\"stability_resets\",\"reference_invalidations\",\"capture_faults\"],\"rows\":[",
        (unsigned)next, timing_history ? P4_HISTORY_MINUTES : 0,
        timing_history_psram ? "PSRAM" : timing_history ? "internal" : "none",
        heap_caps_get_total_size(MALLOC_CAP_SPIRAM), heap_caps_get_free_size(MALLOC_CAP_SPIRAM),
        heap_caps_get_free_size(caps),
        heap_caps_get_minimum_free_size(caps), heap_caps_get_largest_free_block(caps));
    if (length < 0 || (size_t)length >= sizeof(body))
        return httpd_resp_send_err(req, HTTPD_500_INTERNAL_SERVER_ERROR, "History response too large");
    size_t used = (size_t)length;
    for (size_t i = 0; i < count; ++i) {
        const p4_history_minute_t *row = &page[i];
        length = snprintf(body + used, sizeof(body) - used, "%s[%u,%u,%u,%u,%u,%u,%u,%u,%u,%u,%u]",
            i ? "," : "", (unsigned)row->minute, (unsigned)row->samples, (unsigned)row->gps_samples,
            (unsigned)row->rtc_samples, (unsigned)row->phase_samples, (unsigned)row->peak_phase_ns,
            (unsigned)row->max_message_age_ms, (unsigned)row->events.phase_resets,
            (unsigned)row->events.stability_resets, (unsigned)row->events.reference_changes,
            (unsigned)row->events.capture_faults);
        if (length < 0 || (size_t)length >= sizeof(body) - used - 2)
            return httpd_resp_send_err(req, HTTPD_500_INTERNAL_SERVER_ERROR, "History response too large");
        used += (size_t)length;
    }
    memcpy(body + used, "]}", 2);
    httpd_resp_set_type(req, "application/json");
    httpd_resp_set_hdr(req, "Cache-Control", "no-store");
    esp_err_t result = httpd_resp_send(req, body, used + 2);
    if (result != ESP_OK) __atomic_add_fetch(&http_errors, 1, __ATOMIC_RELAXED);
    return result;
}
/* Explicit diagnostics only; no periodic debug output. PPS bias probing is
 * allowed only after a current navigation fix, never during receiver startup. */
static void poll_pps_pin(const char *label) {
    unsigned low=0,high=0,changes=0;int previous=gpio_get_level(P4_GPS_PPS);
    uint32_t before=__atomic_load_n(&pps_edges,__ATOMIC_RELAXED);
    uint64_t until=now_ns()+3000000000ULL;
    while (now_ns()<until) {
        int level=gpio_get_level(P4_GPS_PPS);if(level)++high;else ++low;
        changes+=level!=previous;previous=level;vTaskDelay(1);
    }
    printf("PPS GPIO%d %s: low=%u high=%u transitions=%u IRQ_edges=%u\n",P4_GPS_PPS,label,low,high,changes,
        (unsigned)(__atomic_load_n(&pps_edges,__ATOMIC_RELAXED)-before));fflush(stdout);
}
#if P4_GNSS_UBX
static void bridge_command(const char *command) {
    uint8_t data[48];
    if (!strcmp(command, "quit")) {
        __atomic_store_n(&gnss_bridge, BRIDGE_EXIT, __ATOMIC_RELEASE);
    } else if (!strncmp(command, "baud ", 5)) {
        char *end;
        long baud = strtol(command + 5, &end, 10);
        if (*end || baud < 9600 || baud > 921600 ||
            uart_wait_tx_done(UART_NUM_1, pdMS_TO_TICKS(500)) != ESP_OK ||
            uart_set_baudrate(UART_NUM_1, (uint32_t)baud) != ESP_OK) {
            puts("GNSS-BRIDGE ERROR");
            return;
        }
    } else if (!strncmp(command, "tx ", 3)) {
        const char *hex = command + 3;
        size_t n = strlen(hex);
        if (!n || n % 2 || n / 2 > sizeof(data) ||
            strspn(hex, "0123456789abcdefABCDEF") != n) {
            puts("GNSS-BRIDGE ERROR");
            return;
        }
        for (size_t i = 0; i < n / 2; ++i) {
            char byte[] = {hex[2*i], hex[2*i+1], 0};
            data[i] = (uint8_t)strtoul(byte, NULL, 16);
        }
        if (uart_write_bytes(UART_NUM_1, data, n / 2) != (int)(n / 2)) {
            puts("GNSS-BRIDGE ERROR");
            return;
        }
    } else if (!strcmp(command, "rx")) {
        int size = uart_read_bytes(UART_NUM_1, data, sizeof(data), 0);
        if (size < 0) { puts("GNSS-BRIDGE ERROR"); return; }
        printf("GNSS-BRIDGE RX ");
        for (int i = 0; i < size; ++i) printf("%02x", data[i]);
        putchar('\n');
        return;
    } else {
        puts("GNSS-BRIDGE ERROR");
        return;
    }
    puts("GNSS-BRIDGE OK");
}
#endif

static void serial_status_task(void *arg) {
    (void)arg;char command[104];size_t used=0;bool overflow=false;
    for (;;) {
        uint8_t byte;
        if (esp_rom_output_rx_one_char(&byte)!=0) {vTaskDelay(pdMS_TO_TICKS(20));continue;}
        if (byte=='\r' || byte=='\n') {
            command[used]=0;
#if P4_GNSS_UBX
            if (__atomic_load_n(&gnss_bridge, __ATOMIC_ACQUIRE) == BRIDGE_ACTIVE) {
                if (overflow) puts("GNSS-BRIDGE ERROR");
                else if (used) bridge_command(command);
                fflush(stdout);
                used=0;overflow=false;
                continue;
            }
            if (!overflow && !strcmp(command, "gnss-eeprom")) {
                printf("GNSS EEPROM %s mask %u\n", settings_eeprom ? "present" : "absent",
                       __atomic_load_n(&constellation_mask, __ATOMIC_ACQUIRE));
                fflush(stdout);
                used=0;
                continue;
            }
            if (!overflow && !strncmp(command, "gnss-mask ", 10)) {
                const char *value = command + 10;
                unsigned mask = (unsigned)strtoul(value, NULL, 10);
                bool valid = *value && strspn(value, "0123456789") == strlen(value) &&
                             mask && constellation_mask_valid(mask);
                puts(valid && save_gnss_mask(mask) ? "GNSS EEPROM saved and verified" :
                     "GNSS EEPROM save failed");
                fflush(stdout);
                used=0;
                continue;
            }
            if (!overflow && !strcmp(command, "gnss-bridge")) {
                __atomic_store_n(&gnss_bridge, BRIDGE_ENTER, __ATOMIC_RELEASE);
                while (__atomic_load_n(&gnss_bridge, __ATOMIC_ACQUIRE) == BRIDGE_ENTER)
                    vTaskDelay(1);
                puts("GNSS-BRIDGE OK");
                fflush(stdout);
                used=0;
                continue;
            }
#endif
            if (!overflow && !strcmp(command,"status")) {
                const size_t capacity = 8192;
                char *body = malloc(capacity);
                int n = body ? build_health_body(body, capacity) : -1;
                if (n >= 0 && (size_t)n < capacity) printf("%s\n", body);
                else puts("Status formatting failed");
                free(body);
                fflush(stdout);
            } else if (!overflow && !strcmp(command,"gps")) {
                uint8_t *bytes = malloc(UART_TRACE_CAPACITY);
                if (!bytes) {
                    puts("GPS UART capture unavailable");
                    fflush(stdout);
                    used = 0;
                    continue;
                }
                portENTER_CRITICAL(&trace_mux);
                uart_trace = bytes;
                uart_trace_count = 0;
                __atomic_store_n(&uart_trace_active, true, __ATOMIC_RELAXED);
                portEXIT_CRITICAL(&trace_mux);
                vTaskDelay(pdMS_TO_TICKS(1200));
                portENTER_CRITICAL(&trace_mux);
                size_t n = uart_trace_count;
                uart_trace = NULL;
                __atomic_store_n(&uart_trace_active, false, __ATOMIC_RELAXED);
                portEXIT_CRITICAL(&trace_mux);
                printf("GPS UART hex:");for (size_t i=0;i<n;++i) printf(" %02x",bytes[i]);
                printf("\nGPS UART ASCII: ");for (size_t i=0;i<n;++i) putchar(bytes[i]>=32&&bytes[i]<=126?bytes[i]:'.');
                free(bytes);
                printf("\n");fflush(stdout);
            } else if (!overflow && !strcmp(command,"pins")) {
                gpio_dump_io_configuration(stdout,(1ULL<<P4_GPS_TX)|(1ULL<<P4_GPS_RX)|(1ULL<<P4_GPS_PPS));
                poll_pps_pin("independent poll");
            } else if (!overflow && !strcmp(command,"update-key")) {
                p4_ota_print_key();
            } else if (!overflow && !strcmp(command,"gpspoll")) {
                __atomic_store_n(&receiver_probe_requested,1,__ATOMIC_RELAXED);
                printf("Receiver identity / Pico NAV-PVT probe requested; use gps and status for results\n");fflush(stdout);
            } else if (!overflow && !strcmp(command,"ppsprobe")) {
                xSemaphoreTake(state_mutex,portMAX_DELAY);
                bool ready=gnss_state.fix && navigation_ns && now_ns()-navigation_ns<3000000000ULL;
                xSemaphoreGive(state_mutex);
                if (!ready) {printf("PPS bias probe requires a fresh GPS fix\n");fflush(stdout);}
                else {
                    __atomic_store_n(&pps_probe_active,1,__ATOMIC_RELAXED);
                    xSemaphoreTake(state_mutex,portMAX_DELAY);p4_clock_fault(&clock_state);xSemaphoreGive(state_mutex);
                    ESP_ERROR_CHECK(gpio_set_pull_mode(P4_GPS_PPS,GPIO_FLOATING));
                    poll_pps_pin("floating");
                    ESP_ERROR_CHECK(gpio_set_pull_mode(P4_GPS_PPS,GPIO_PULLUP_ONLY));
                    poll_pps_pin("pull-up");
                    ESP_ERROR_CHECK(gpio_set_pull_mode(P4_GPS_PPS,GPIO_PULLDOWN_ONLY));
                    poll_pps_pin("pull-down after GPS startup");
                    ESP_ERROR_CHECK(gpio_set_pull_mode(P4_GPS_PPS,P4_GNSS_UBX?GPIO_FLOATING:GPIO_PULLDOWN_ONLY));
                    /* A bias change can create an artificial edge on a floating
                     * wire. Discard any resulting qualification before reuse. */
                    xSemaphoreTake(state_mutex,portMAX_DELAY);p4_clock_fault(&clock_state);xSemaphoreGive(state_mutex);
                    __atomic_store_n(&pps_probe_active,0,__ATOMIC_RELAXED);
                    printf("PPS normal input bias restored; clock must reacquire\n");fflush(stdout);
                }
            } else if (used || overflow) {printf("Commands: status, gps, pins, gpspoll, ppsprobe, update-key\n");fflush(stdout);}
            used=0;overflow=false;
        } else if (used<sizeof(command)-1) command[used++]=(char)byte;
        else overflow=true;
    }
}
#if P4_GNSS_UBX
extern const char gnss_html_start[] asm("_binary_gnss_html_start");

static esp_err_t gnss_settings_page(httpd_req_t *req) {
    return httpd_resp_sendstr(req, gnss_html_start);
}

static esp_err_t gnss_settings_get(httpd_req_t *req) {
    char response[128];
    xSemaphoreTake(state_mutex, portMAX_DELAY);
    unsigned mask = __atomic_load_n(&constellation_mask, __ATOMIC_ACQUIRE);
    bool ready = receiver_configured && verified_constellation_mask == mask;
    xSemaphoreGive(state_mutex);
    snprintf(response, sizeof(response), "{\"mask\":%u,\"eeprom\":%s,\"verified\":%s}",
             mask, settings_eeprom ? "true" : "false", ready ? "true" : "false");
    httpd_resp_set_type(req, "application/json");
    return httpd_resp_sendstr(req, response);
}

static esp_err_t gnss_settings_save(httpd_req_t *req) {
    char body[4] = {0};
    if (!req->content_len || req->content_len >= sizeof(body))
        return httpd_resp_send_err(req, HTTPD_400_BAD_REQUEST, "Invalid constellation mask");
    size_t received = 0;
    while (received < req->content_len) {
        int n = httpd_req_recv(req, body + received, req->content_len - received);
        if (n <= 0) return httpd_resp_send_err(req, HTTPD_400_BAD_REQUEST, "Incomplete request");
        received += n;
    }
    unsigned mask = (unsigned)strtoul(body, NULL, 10);
    if (strspn(body, "0123456789") != received || !mask || !constellation_mask_valid(mask))
        return httpd_resp_send_err(req, HTTPD_400_BAD_REQUEST, "Invalid constellation mask");
    if (__atomic_load_n(&gnss_bridge, __ATOMIC_ACQUIRE) != BRIDGE_NORMAL) {
        httpd_resp_set_status(req, "503 Service Unavailable");
        return httpd_resp_sendstr(req, "GNSS maintenance active");
    }
    if (!save_gnss_mask(mask)) {
        httpd_resp_set_status(req, "503 Service Unavailable");
        return httpd_resp_sendstr(req, "EEPROM write or readback unavailable");
    }
    httpd_resp_set_status(req, "202 Accepted");
    return httpd_resp_sendstr(req, "Saved and verified in EEPROM. The receiver is applying the selection.");
}
#endif

#if P4_GPSDO
static uint32_t gpsdo_period(void) {
    if (__atomic_load_n(&gnss_bridge, __ATOMIC_ACQUIRE) != BRIDGE_NORMAL) return 0;
    xSemaphoreTake(state_mutex, portMAX_DELAY);
    p4_clock_view_t view = p4_clock_read_view(&clock_state, now_ns());
    uint32_t period = view.sample.locked && clock_state.samples >= 60 && clock_state.regression.ready
        ? clock_state.frequency_period_ns : 0;
    xSemaphoreGive(state_mutex);
    return period;
}

#endif

void app_main(void) {
    p4_ota_init();
    state_mutex = xSemaphoreCreateMutex();status_mutex=xSemaphoreCreateMutex();assert(state_mutex&&status_mutex);
    start_timers();
    assert(xTaskCreate(timing_task, "pps", 4096, NULL, 18, NULL) == pdPASS);
    start_rtc();
    start_settings_eeprom();
#if P4_GNSS_UBX
    start_gnss_settings();
#endif
    start_gnss();
    history_mutex = xSemaphoreCreateMutex();
    assert(history_mutex);
    timing_history = heap_caps_calloc(1, sizeof(*timing_history), MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT);
    timing_history_psram = timing_history != NULL;
    if (!timing_history) timing_history = heap_caps_calloc(1, sizeof(*timing_history), MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
    if (timing_history)
        assert(xTaskCreate(history_task, "timing-history", 2048, NULL, 2, NULL) == pdPASS);
    assert(xTaskCreate(serial_status_task,"serial-status",8192,NULL,3,NULL)==pdPASS);
    start_ethernet();
    assert(xTaskCreate(ntp_task, "ntp-server", 6144, NULL, 10, NULL) == pdPASS);
    httpd_config_t cfg = HTTPD_DEFAULT_CONFIG(); cfg.stack_size = 8192; cfg.max_open_sockets = 4;
    cfg.max_uri_handlers = 28;
    cfg.lru_purge_enable = true; cfg.recv_wait_timeout = cfg.send_wait_timeout = 3;
    httpd_handle_t http; ESP_ERROR_CHECK(httpd_start(&http, &cfg));
    httpd_uri_t home = {.uri = "/", .method = HTTP_GET, .handler = page_handler};
    httpd_uri_t health = {.uri = "/api/health", .method = HTTP_GET, .handler = health_handler};
    ESP_ERROR_CHECK(httpd_register_uri_handler(http, &home)); ESP_ERROR_CHECK(httpd_register_uri_handler(http, &health));
    const httpd_uri_t history = {.uri = "/api/history", .method = HTTP_GET, .handler = history_handler};
    ESP_ERROR_CHECK(httpd_register_uri_handler(http, &history));
#if P4_GNSS_UBX
    const httpd_uri_t gnss_routes[] = {
        {.uri="/gnss", .method=HTTP_GET, .handler=gnss_settings_page},
        {.uri="/api/gnss/config", .method=HTTP_GET, .handler=gnss_settings_get},
        {.uri="/api/gnss/config", .method=HTTP_POST, .handler=gnss_settings_save},
    };
    for (size_t i=0; i<sizeof(gnss_routes)/sizeof(gnss_routes[0]); ++i)
        ESP_ERROR_CHECK(httpd_register_uri_handler(http, &gnss_routes[i]));
#endif
#if P4_GPSDO
    ESP_ERROR_CHECK(p4_gpsdo_start(http, gpsdo_period, settings_eeprom, settings_eeprom_mutex));
#endif
    ESP_ERROR_CHECK(p4_ota_register(http));
    ESP_ERROR_CHECK(p4_ptp_register(http));
    ESP_LOGI(TAG, "GNSS %s: RX GPIO%d TX GPIO%d PPS GPIO%d; Ethernet only", P4_GNSS_UBX ? "UBX" : "L76K", P4_GPS_RX, P4_GPS_TX, P4_GPS_PPS);
}
