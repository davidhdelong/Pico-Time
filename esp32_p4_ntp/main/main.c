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
#include "driver/i2c_master.h"
#include "driver/pulse_cnt.h"
#include "esp_etm.h"
#include "esp_eth.h"
#include "esp_event.h"
#include "esp_http_server.h"
#include "esp_log.h"
#include "esp_netif.h"
#include "esp_system.h"
#include "esp_rom_serial_output.h"
#include "lwip/inet.h"
#include "board.h"
#include "gnss.h"
#include "p4_clock.h"
#include "p4_ota.h"
#include "../../timezone_lookup.h"
#include "../../generated/timezone_data.h"

static const char *TAG = "pico-time-p4";
static gptimer_handle_t edge_timer, read_timer;
static uint64_t read_origin_ns, origin_bound_ns;
static QueueHandle_t pps_queue, uart_queue;
static SemaphoreHandle_t state_mutex, status_mutex;
static p4_clock_t clock_state;
static p4_gnss_t gnss_state;
static bool link_up, ip_ready;
static bool receiver_configured = !P4_GNSS_UBX;
static char ip_address[16] = "0.0.0.0";
static uint64_t position_ns, navigation_ns;
static uint32_t queue_drops, ntp_requests, ntp_bad, ntp_limited, ntp_errors, http_requests, http_errors, uart_errors;
static portMUX_TYPE trace_mux=portMUX_INITIALIZER_UNLOCKED;
static uint8_t uart_trace[2048];static uint32_t uart_trace_count;
static uint32_t receiver_probe_requested,pps_probe_active;
static uint32_t gnss_ubx_frames,gnss_nmea_frames;
static uint32_t uart_rx_bytes, gnss_frames, gnss_utc_messages, config_attempts, config_acks, config_nacks, pps_edges;
static const char *dashboard =
    "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'>"
    "<title>Pico Time · Ethernet</title><style>body{background:#101820;color:#eef5fa;font:16px system-ui;margin:3em auto;padding:0 1em;max-width:55em}"
    "section{background:#1a2934;padding:1.5em;border-radius:1em}dt{color:#a5bbca}dd{margin:0 0 1em;font-size:1.2em}a{color:#8bd5ff}</style>"
    "<h1>Pico Time · ESP32-P4 Ethernet</h1><p id=status>Connecting</p><section><dl>"
    "<dt>UTC snapshot</dt><dd id=utc>—</dd><dt>Local time</dt><dd id=local>—</dd>"
    "<dt>Clock uncertainty</dt><dd id=error>—</dd><dt>GPS / PPS</dt><dd id=gps>—</dd>"
    "<dt>RTC / holdover</dt><dd id=rtc>—</dd><dt>Timezone data</dt><dd id=tz>—</dd><dt>Ethernet</dt><dd id=eth>—</dd><dt>Timing counters</dt><dd id=counters>—</dd></dl></section>"
    "<p>UTC timing uses GNSS/PPS with optional qualified DS3231 holdover. Local time is presentation only."
    " Ethernet packet timestamps are software timestamps; this server does not advertise PTP or hardware NTP packet timestamping.</p>"
    "<a href=/api/health>Health JSON</a> · <a href=/update>Firmware update</a><script>const put=(id,v)=>document.getElementById(id).textContent=v;"
    "async function poll(){if(document.hidden){setTimeout(poll,2000);return}const ac=new AbortController(),t=setTimeout(()=>ac.abort(),4000);"
    "try{let r=await fetch('/api/health',{cache:'no-store',signal:ac.signal});if(!r.ok)throw Error(r.status);let d=await r.json();"
    "put('status',d.clock_state+' · '+d.gnss+' · firmware '+d.version);put('utc',d.utc||'Unqualified');put('local',d.local_time||'Unavailable');"
    "put('error',d.clock_uncertainty_us===null?'Unqualified':d.clock_uncertainty_us.toFixed(1)+' µs');"
    "put('gps',(d.fix?'Fix':'No fix')+' · '+d.sats+' satellites · PPS '+(d.pps?'present':'absent'));"
    "put('rtc',!d.rtc_present?'Not connected':d.rtc_osf?'Oscillator stopped / waiting for GPS sync':"
    "(d.rtc_qualified?'Qualified':'Learning')+' · 32 kHz '+(d.rtc_32k_qualified?'qualified':d.rtc_32k_present?'learning':'absent'));"
    "put('tz',d.timezone_name+' · rules '+d.timezone_data_version+' / boundaries '+d.timezone_boundary_version);put('eth',d.ethernet_link?d.ip:'Link down');put('counters',d.ntp_requests+' NTP requests · '+d.pps_capture_faults+' capture faults · '+d.queue_drops+' queue drops');"
    "}catch(e){put('status','Device unavailable · displayed values are historical')}finally{clearTimeout(t);setTimeout(poll,2000)}}poll()</script></html>";

static uint64_t IRAM_ATTR now_ns(void) {
    uint64_t ticks = 0;
    ESP_ERROR_CHECK(gptimer_get_raw_count(read_timer, &ticks));
    return read_origin_ns + ticks * P4_TICK_NS;
}
static void IRAM_ATTR on_pps(void *arg) {
    (void)arg;
    __atomic_add_fetch(&pps_edges,1,__ATOMIC_RELAXED);
    if (__atomic_load_n(&pps_probe_active,__ATOMIC_RELAXED)) return;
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
    uint64_t before, after;
    ESP_ERROR_CHECK(gptimer_get_raw_count(edge_timer, &before));
    ESP_ERROR_CHECK(gptimer_start(read_timer));
    ESP_ERROR_CHECK(gptimer_get_raw_count(edge_timer, &after));
    read_origin_ns = (before + (after - before) / 2u) * P4_TICK_NS;
    origin_bound_ns = (after - before) * P4_TICK_NS + 2u * P4_TICK_NS;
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
    for (;;) {
        p4_ota_heartbeat(P4_UPDATE_PPS_LIVE);
        uint64_t ticks;
        if (xQueueReceive(pps_queue, &ticks, pdMS_TO_TICKS(100)) != pdTRUE) continue;
        uint64_t now = now_ns(), ns = ticks * P4_TICK_NS;
        uint32_t drops = (unsigned)__atomic_load_n(&queue_drops, __ATOMIC_RELAXED);
        xSemaphoreTake(state_mutex, portMAX_DELAY);
        if (drops != previous_drops || now < ns || now - ns > 200000000ULL) {
            p4_clock_fault(&clock_state); previous_drops = drops;
            /* Retire the whole untrusted stream, not just its last entry. */
            while (xQueueReceive(pps_queue, &ticks, 0) == pdTRUE) {}
        } else p4_clock_pps(&clock_state, ns);
        xSemaphoreGive(state_mutex);
    }
}
/* The RTC task is the only I2C owner. No blocking bus operation holds state_mutex. */
static i2c_master_dev_handle_t rtc_device;
static i2c_master_bus_handle_t rtc_bus;
static gptimer_handle_t sqw_timer;
static uint64_t sqw_origin_ns;
typedef struct { uint64_t ns; bool high; } sqw_event_t;
typedef struct { uint64_t ns; uint32_t sequence; } signal_event_t;
static QueueHandle_t sqw_queue, signal_queue;
static uint32_t sqw_drops, signal_drops;
static bool rtc_read_adapter(void *ctx,uint8_t reg,uint8_t *out,size_t n) {
    return i2c_master_transmit_receive(ctx,&reg,1,out,n,20)==ESP_OK;
}
static bool rtc_write_adapter(void *ctx,uint8_t reg,const uint8_t *data,size_t n) {
    uint8_t frame[20];if (n>sizeof(frame)-1) return false;
    frame[0]=reg;memcpy(frame+1,data,n);
    return i2c_master_transmit(ctx,frame,n+1,20)==ESP_OK;
}
static void IRAM_ATTR on_sqw(void *arg) {
    (void)arg;uint64_t ticks=0;BaseType_t wake=pdFALSE;
    if (gptimer_get_captured_count(sqw_timer,&ticks)!=ESP_OK) {
        __atomic_add_fetch(&sqw_drops,1,__ATOMIC_RELAXED);return;
    }
    sqw_event_t event={.ns=sqw_origin_ns+ticks*P4_TICK_NS,.high=gpio_get_level(P4_RTC_SQW)!=0};
    if (xQueueSendFromISR(sqw_queue,&event,&wake)!=pdTRUE) __atomic_add_fetch(&sqw_drops,1,__ATOMIC_RELAXED);
    if (wake) portYIELD_FROM_ISR();
}
static bool IRAM_ATTR on_signal(pcnt_unit_handle_t unit,const pcnt_watch_event_data_t *event,void *arg) {
    (void)unit;(void)arg;static uint32_t halves;
    if (event->watch_point_value!=16384) return false;
    if (++halves&1) return false;
    signal_event_t v={.ns=now_ns(),.sequence=halves/2};BaseType_t wake=pdFALSE;
    if (xQueueSendFromISR(signal_queue,&v,&wake)!=pdTRUE) __atomic_add_fetch(&signal_drops,1,__ATOMIC_RELAXED);
    return wake==pdTRUE;
}
static void rtc_capture_task(void *arg) {
    (void)arg;uint32_t seen_sqw=0,seen_signal=0;
    for (;;) {
        sqw_event_t edge;
        if (xQueueReceive(sqw_queue,&edge,pdMS_TO_TICKS(20))==pdTRUE) {
            uint64_t now=now_ns();uint32_t drops=__atomic_load_n(&sqw_drops,__ATOMIC_RELAXED);
            xSemaphoreTake(state_mutex,portMAX_DELAY);
            if (drops!=seen_sqw || now<edge.ns || now-edge.ns>100000000ULL) {
                p4_rtc_invalidate(&clock_state.rtc);++clock_state.rtc.capture_faults;
                while (xQueueReceive(sqw_queue,&edge,0)==pdTRUE) {}
            } else {
                p4_sample_t sample=p4_clock_sample(&clock_state,now);
                p4_rtc_edge(&clock_state.rtc,edge.ns,edge.high,sample.locked,clock_state.trusted_ns,
                    clock_state.trusted_epoch_s,clock_state.period_ns,clock_state.samples,
                    sample.uncertainty.total_ns);
            }
            seen_sqw=drops;xSemaphoreGive(state_mutex);
        }
        signal_event_t signal;
        while (xQueueReceive(signal_queue,&signal,0)==pdTRUE) {
            uint32_t drops=__atomic_load_n(&signal_drops,__ATOMIC_RELAXED);
            xSemaphoreTake(state_mutex,portMAX_DELAY);
            if (seen_signal!=drops) clock_state.rtc.signal=(rtc_32k_t){0};
            p4_sample_t sample=p4_clock_sample(&clock_state,signal.ns);
            rtc_32k_observe(&clock_state.rtc.signal,signal.ns,signal.sequence,sample.locked,clock_state.period_ns);
            seen_signal=drops;xSemaphoreGive(state_mutex);
        }
    }
}
static void rtc_bus_task(void *arg) {
    (void)arg;p4_rtc_bus_t bus={.ctx=rtc_device,.read=rtc_read_adapter,.write=rtc_write_adapter};
    bool configured=false;
    for (;;) {
        p4_rtc_registers_t v={0};bool changed=false;
        bool ok=(configured || i2c_master_probe(rtc_bus,0x68,20)==ESP_OK) && p4_rtc_read(&bus,&v);
        if (ok && (!configured || (v.control&0xdf)!=0x40 || !(v.status&8))) {
            changed=true;configured=p4_rtc_configure(&bus);ok=configured && p4_rtc_read(&bus,&v);
        }
        if (!ok) configured=false;
        uint64_t now=now_ns();bool set=false;int64_t epoch=0;
        xSemaphoreTake(state_mutex,portMAX_DELAY);
        if (changed) p4_rtc_invalidate(&clock_state.rtc);
        p4_rtc_update(&clock_state.rtc,&v,ok,now);
        p4_sample_t sample=p4_clock_sample(&clock_state,now);
        if (ok && sample.locked && (!clock_state.rtc.calendar_valid || llabs(v.epoch_s-sample.time.unix_sec)>=5)) {
            epoch=sample.time.unix_sec;set=true;
            p4_rtc_invalidate(&clock_state.rtc);clock_state.rtc.calendar_valid=false;
        }
        xSemaphoreGive(state_mutex);
        if (set) {
            bool written=p4_rtc_set_calendar(&bus,epoch);
            ok=written && p4_rtc_read(&bus,&v);
            xSemaphoreTake(state_mutex,portMAX_DELAY);
            if (ok) ++clock_state.rtc.writes;else ++clock_state.rtc.write_errors;
            p4_rtc_update(&clock_state.rtc,&v,ok,now_ns());
            xSemaphoreGive(state_mutex);
        }
        vTaskDelay(pdMS_TO_TICKS(1000));
    }
}
static void start_rtc(void) {
    i2c_master_bus_config_t cfg={.i2c_port=I2C_NUM_0,.sda_io_num=P4_RTC_SDA,.scl_io_num=P4_RTC_SCL,
        .clk_source=I2C_CLK_SRC_DEFAULT,.glitch_ignore_cnt=7,.flags.enable_internal_pullup=true};
    ESP_ERROR_CHECK(i2c_new_master_bus(&cfg,&rtc_bus));
    i2c_device_config_t device={.dev_addr_length=I2C_ADDR_BIT_LEN_7,.device_address=0x68,.scl_speed_hz=100000};
    ESP_ERROR_CHECK(i2c_master_bus_add_device(rtc_bus,&device,&rtc_device));
    sqw_queue=xQueueCreate(16,sizeof(sqw_event_t));signal_queue=xQueueCreate(8,sizeof(signal_event_t));assert(sqw_queue&&signal_queue);
    gptimer_config_t timer={.clk_src=GPTIMER_CLK_SRC_DEFAULT,.direction=GPTIMER_COUNT_UP,.resolution_hz=P4_TIMER_HZ};
    ESP_ERROR_CHECK(gptimer_new_timer(&timer,&sqw_timer));ESP_ERROR_CHECK(gptimer_enable(sqw_timer));
    uint64_t before=now_ns();ESP_ERROR_CHECK(gptimer_start(sqw_timer));uint64_t after=now_ns();
    sqw_origin_ns=before+(after-before)/2;
    clock_state.rtc.capture_bound_ns=after-before+2*P4_TICK_NS;
    gpio_config_t pin={.pin_bit_mask=1ULL<<P4_RTC_SQW,.mode=GPIO_MODE_INPUT,.pull_up_en=GPIO_PULLUP_ENABLE,.intr_type=GPIO_INTR_ANYEDGE};
    ESP_ERROR_CHECK(gpio_config(&pin));
    gpio_etm_event_config_t ge={.edge=GPIO_ETM_EVENT_EDGE_ANY};esp_etm_event_handle_t event;
    ESP_ERROR_CHECK(gpio_new_etm_event(&ge,&event));ESP_ERROR_CHECK(gpio_etm_event_bind_gpio(event,P4_RTC_SQW));
    gptimer_etm_task_config_t tc={.task_type=GPTIMER_ETM_TASK_CAPTURE};esp_etm_task_handle_t task;
    ESP_ERROR_CHECK(gptimer_new_etm_task(sqw_timer,&tc,&task));
    esp_etm_channel_config_t cc={0};esp_etm_channel_handle_t channel;
    ESP_ERROR_CHECK(esp_etm_new_channel(&cc,&channel));ESP_ERROR_CHECK(esp_etm_channel_connect(channel,event,task));ESP_ERROR_CHECK(esp_etm_channel_enable(channel));
    ESP_ERROR_CHECK(gpio_isr_handler_add(P4_RTC_SQW,on_sqw,NULL));
    pcnt_unit_config_t pc={.low_limit=-1,.high_limit=16384};pcnt_unit_handle_t counter;
    ESP_ERROR_CHECK(pcnt_new_unit(&pc,&counter));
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

static void ethernet_event(void *arg, esp_event_base_t base, int32_t id, void *data) {
    (void)arg;
    xSemaphoreTake(state_mutex, portMAX_DELAY);
    if (base == ETH_EVENT) {
        if (id == ETHERNET_EVENT_CONNECTED) link_up = true;
        if (id == ETHERNET_EVENT_DISCONNECTED || id == ETHERNET_EVENT_STOP) {
            link_up = ip_ready = false; strcpy(ip_address, "0.0.0.0");
        }
    } else if (base == IP_EVENT && id == IP_EVENT_ETH_GOT_IP) {
        ip_event_got_ip_t *e = data;
        snprintf(ip_address, sizeof(ip_address), IPSTR, IP2STR(&e->ip_info.ip));
        ip_ready = true; ESP_LOGI(TAG, "NTP UDP/123; dashboard http://%s/", ip_address);
    } else if (base == IP_EVENT && id == IP_EVENT_ETH_LOST_IP) ip_ready = false;
    xSemaphoreGive(state_mutex);
}
static void start_ethernet(void) {
    ESP_ERROR_CHECK(esp_netif_init()); ESP_ERROR_CHECK(esp_event_loop_create_default());
    ESP_ERROR_CHECK(esp_event_handler_register(ETH_EVENT, ESP_EVENT_ANY_ID, ethernet_event, NULL));
    ESP_ERROR_CHECK(esp_event_handler_register(IP_EVENT, IP_EVENT_ETH_GOT_IP, ethernet_event, NULL));
    ESP_ERROR_CHECK(esp_event_handler_register(IP_EVENT, IP_EVENT_ETH_LOST_IP, ethernet_event, NULL));
    eth_mac_config_t mc = ETH_MAC_DEFAULT_CONFIG();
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
    ESP_ERROR_CHECK(esp_netif_set_hostname(netif, "pico-time-p4"));
    ESP_ERROR_CHECK(esp_netif_attach(netif, esp_eth_new_netif_glue(eth)));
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
static void configure_ubx(void) {
    uint8_t frame[160];size_t n=p4_gnss_ubx_config(frame,sizeof(frame));assert(n);
    char port[96];size_t port_n=p4_gnss_ubx_uart_config(port,sizeof(port));assert(port_n);
    __atomic_add_fetch(&config_attempts,1,__ATOMIC_RELAXED);
    uart_write_bytes(UART_NUM_1,port,port_n);
    ESP_ERROR_CHECK(uart_wait_tx_done(UART_NUM_1,pdMS_TO_TICKS(200)));
    vTaskDelay(pdMS_TO_TICKS(100));
    uart_write_bytes(UART_NUM_1,frame,n);
    ESP_ERROR_CHECK(uart_wait_tx_done(UART_NUM_1,pdMS_TO_TICKS(200)));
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
static void gnss_task(void *arg) {
    (void)arg;
    static ubx_parser_t parser; static ubx_frame_t frame;
    ubx_parser_init(&parser);
    char line[192]; size_t used = 0; uint64_t first_ns = 0;
#if P4_GNSS_UBX
    uint64_t last_config=now_ns();
#endif
    for (;;) {
        p4_ota_heartbeat(P4_UPDATE_GNSS_LIVE);
        if (__atomic_exchange_n(&receiver_probe_requested,0,__ATOMIC_RELAXED)) probe_receiver();
#if P4_GNSS_UBX
        uint64_t tick=now_ns();
        if (tick-last_config>=5000000000ULL) {
            last_config=tick;
            xSemaphoreTake(state_mutex,portMAX_DELAY);bool configured=receiver_configured;xSemaphoreGive(state_mutex);
            if (!configured) configure_ubx();
        }
#endif
        uart_event_t event;
        while (xQueueReceive(uart_queue, &event, 0) == pdTRUE) {
            if (event.type == UART_FIFO_OVF || event.type == UART_BUFFER_FULL || event.type == UART_FRAME_ERR || event.type == UART_PARITY_ERR) {
                uart_flush_input(UART_NUM_1); used = 0; ubx_parser_init(&parser);
                __atomic_add_fetch(&uart_errors, 1, __ATOMIC_RELAXED);
                xSemaphoreTake(state_mutex, portMAX_DELAY); p4_clock_fault(&clock_state); xSemaphoreGive(state_mutex);
            }
        }
        uint8_t byte;
        if (uart_read_bytes(UART_NUM_1, &byte, 1, pdMS_TO_TICKS(10)) != 1) continue;
        uint64_t received = now_ns();
        __atomic_add_fetch(&uart_rx_bytes,1,__ATOMIC_RELAXED);
        portENTER_CRITICAL(&trace_mux);
        uart_trace[uart_trace_count++%sizeof(uart_trace)]=byte;
        portEXIT_CRITICAL(&trace_mux);
        if (P4_GNSS_UBX) {
            if (ubx_parser_feed(&parser, byte, received, &frame)) {
                __atomic_add_fetch(&gnss_frames,1,__ATOMIC_RELAXED);
                __atomic_add_fetch(&gnss_ubx_frames,1,__ATOMIC_RELAXED);
                bool accepted;
                if (p4_gnss_config_ack(&frame, &accepted)) {
                    if (accepted) __atomic_add_fetch(&config_acks,1,__ATOMIC_RELAXED);
                    else __atomic_add_fetch(&config_nacks,1,__ATOMIC_RELAXED);
                    xSemaphoreTake(state_mutex, portMAX_DELAY);
                    receiver_configured = accepted;
                    if (!accepted) p4_clock_fault(&clock_state);
                    xSemaphoreGive(state_mutex);
                    ESP_LOGI(TAG, "Receiver UTC/PPS configuration %s", accepted ? "accepted" : "REJECTED");
                }
                p4_gnss_t msg; if (p4_gnss_ubx(&frame, &msg)) accept_gnss(msg, frame.first_byte_ns);
            }
        }
        /* NMEA is also observed in UBX builds for diagnosis/navigation, but it
         * cannot bypass the configured UBX NAV-PVT UTC acceptance path. */
        {
            if (byte == '$') { used = 0; first_ns = received; }
            if (byte == '\r') continue;
            if (byte == '\n') {
                if (used) { line[used] = 0; p4_gnss_t msg; if (p4_gnss_nmea(line, &msg)) {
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
    ESP_ERROR_CHECK(uart_driver_install(UART_NUM_1, 4096, 0, 32, &uart_queue, 0));
#if !P4_GNSS_UBX
    vTaskDelay(pdMS_TO_TICKS(200)); send_nmea("PCAS01,5");
    vTaskDelay(pdMS_TO_TICKS(150)); ESP_ERROR_CHECK(uart_set_baudrate(UART_NUM_1, 115200));
    send_nmea("PCAS02,1000"); send_nmea("PCAS03,1,0,1,0,1,0,0,0,0,0,,,0,0");
#else
    vTaskDelay(pdMS_TO_TICKS(200));configure_ubx();
#endif
    assert(xTaskCreate(gnss_task, "gnss", 8192, NULL, 12, NULL) == pdPASS);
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
static void ntp_task(void *arg) {
    (void)arg; static rate_entry_t rates[32];
    for (;;) {
        int fd = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
        struct sockaddr_in local = {.sin_family = AF_INET, .sin_port = htons(123), .sin_addr.s_addr = htonl(INADDR_ANY)};
        if (fd < 0 || bind(fd, (struct sockaddr *)&local, sizeof(local)) != 0) {
            if (fd >= 0) close(fd);
            __atomic_add_fetch(&ntp_errors, 1, __ATOMIC_RELAXED); vTaskDelay(pdMS_TO_TICKS(1000)); continue;
        }
        struct timeval timeout={.tv_sec=1};
        if (setsockopt(fd,SOL_SOCKET,SO_RCVTIMEO,&timeout,sizeof(timeout))!=0) {
            close(fd);__atomic_add_fetch(&ntp_errors,1,__ATOMIC_RELAXED);vTaskDelay(pdMS_TO_TICKS(1000));continue;
        }
        for (;;) {
            p4_ota_heartbeat(P4_UPDATE_NTP_LIVE);
            uint8_t request[513], reply[48]; struct sockaddr_in peer; socklen_t size = sizeof(peer);
            int n = recvfrom(fd, request, sizeof(request), 0, (struct sockaddr *)&peer, &size);
            uint64_t rx = now_ns();
            if (n<0 && (errno==EAGAIN || errno==EWOULDBLOCK || errno==EINTR)) continue;
            if (n<0) break;
            __atomic_add_fetch(&ntp_requests, 1, __ATOMIC_RELAXED);
            if (!rate_ok(rates, peer.sin_addr.s_addr, rx)) { __atomic_add_fetch(&ntp_limited, 1, __ATOMIC_RELAXED); continue; }
            xSemaphoreTake(state_mutex, portMAX_DELAY);
            bool good = p4_ntp_reply(&clock_state, request, (size_t)n, rx, now_ns(), reply);
            xSemaphoreGive(state_mutex);
            if (!good) { __atomic_add_fetch(&ntp_bad, 1, __ATOMIC_RELAXED); continue; }
            if (sendto(fd, reply, sizeof(reply), 0, (struct sockaddr *)&peer, size) != sizeof(reply))
                __atomic_add_fetch(&ntp_errors, 1, __ATOMIC_RELAXED);
        }
        close(fd); __atomic_add_fetch(&ntp_errors, 1, __ATOMIC_RELAXED);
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
    uint64_t now = now_ns(); p4_sample_t sample; p4_gnss_t gps;
    uint64_t faults, rejects, position_age;bool nav_fresh; uint32_t period, samples; bool link, ready, configured;
    struct {
        bool present,osf,calendar,sqw,qualified,signal_present,signal_qualified;
        int aging;double temperature,hz;uint32_t errors,writes,write_errors,phase_samples,capture_faults;
        uint64_t holdover_error,holdover_age;double frequency_ppm;
    } rtc;
    char ip[16];
    xSemaphoreTake(state_mutex, portMAX_DELAY);
    sample = p4_clock_sample(&clock_state, now); gps = gnss_state;
    faults = clock_state.capture_faults; rejects = clock_state.rejected;
    period = clock_state.period_ns; samples = clock_state.samples;
    position_age = now >= position_ns ? now - position_ns : UINT64_MAX;
    nav_fresh=timing_edge_fresh(now,navigation_ns,3000000000ULL);
    link = link_up; ready = ip_ready; memcpy(ip, ip_address, sizeof(ip));
    configured = receiver_configured;
    const p4_rtc_t *r=&clock_state.rtc;
    rtc.present=r->present;rtc.osf=r->osf;rtc.calendar=r->calendar_valid;
    rtc.sqw=timing_edge_fresh(now,r->raw_edge_ns,2500000000ULL);rtc.qualified=p4_rtc_qualified(r,now);
    rtc.signal_present=timing_edge_fresh(now,r->signal.last_ns,2500000000ULL);
    rtc.signal_qualified=rtc.signal_present && r->signal.valid;
    rtc.aging=r->aging;rtc.temperature=r->temperature;
    rtc.hz=rtc.signal_present && r->signal.samples ? 32768.0*(1.0+r->signal.frequency_error_ppm/1e6) : 0;
    rtc.errors=r->i2c_errors;rtc.writes=r->writes;rtc.write_errors=r->write_errors;
    rtc.phase_samples=r->phase.sample_count;rtc.capture_faults=r->capture_faults;
    rtc.holdover_age=clock_state.holdover.active && now>=r->reference_ns ? (now-r->reference_ns)/1000000000ULL : 0;
    rtc.holdover_error=clock_state.holdover.active ? rtc_holdover_error_ns(&clock_state.holdover,now) : 0;
    rtc.frequency_ppm=r->frequency.valid ? r->frequency.frequency_error_ppm : 0;
    xSemaphoreGive(state_mutex);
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
    return snprintf(body, capacity,
        "{\"version\":\"0.3.0\",\"device\":\"ESP32-P4 Ethernet NTP server\",\"gnss\":\"%s\",\"receiver_configured\":%s,"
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
        "\"uart_rx_bytes\":%u,\"gnss_frames\":%u,\"gnss_utc_messages\":%u,\"gps_config_attempts\":%u,"
        "\"gps_config_acks\":%u,\"gps_config_nacks\":%u,\"pps_edges\":%u,\"pps_pin_level\":%d,\"gnss_ubx_frames\":%u,\"gnss_nmea_frames\":%u}",
        P4_GNSS_UBX ? "UBX" : "L76K", configured ? "true" : "false", unix_s,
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
        (unsigned)__atomic_load_n(&gnss_utc_messages,__ATOMIC_RELAXED),(unsigned)__atomic_load_n(&config_attempts,__ATOMIC_RELAXED),
        (unsigned)__atomic_load_n(&config_acks,__ATOMIC_RELAXED),(unsigned)__atomic_load_n(&config_nacks,__ATOMIC_RELAXED),
        (unsigned)__atomic_load_n(&pps_edges,__ATOMIC_RELAXED),gpio_get_level(P4_GPS_PPS),
        (unsigned)__atomic_load_n(&gnss_ubx_frames,__ATOMIC_RELAXED),
        (unsigned)__atomic_load_n(&gnss_nmea_frames,__ATOMIC_RELAXED));
}
static int build_health_body(char *body,size_t capacity) {
    xSemaphoreTake(status_mutex,portMAX_DELAY);
    int n=build_health_body_unlocked(body,capacity);
    xSemaphoreGive(status_mutex);return n;
}
static esp_err_t health_handler(httpd_req_t *req) {
    __atomic_add_fetch(&http_requests,1,__ATOMIC_RELAXED);
    char body[4096];int n=build_health_body(body,sizeof(body));
    if (n < 0 || n >= (int)sizeof(body)) return httpd_resp_send_err(req, HTTPD_500_INTERNAL_SERVER_ERROR, "Health response too large");
    httpd_resp_set_type(req, "application/json"); httpd_resp_set_hdr(req, "Cache-Control", "no-store");
    esp_err_t result = httpd_resp_send(req, body, n);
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
static void serial_status_task(void *arg) {
    (void)arg;char command[24];size_t used=0;bool overflow=false;
    for (;;) {
        uint8_t byte;
        if (esp_rom_output_rx_one_char(&byte)!=0) {vTaskDelay(pdMS_TO_TICKS(20));continue;}
        if (byte=='\r' || byte=='\n') {
            command[used]=0;
            if (!overflow && !strcmp(command,"status")) {
                char body[4096];int n=build_health_body(body,sizeof(body));
                if (n>=0 && n<(int)sizeof(body)) printf("%s\n",body);
                else printf("Status formatting failed\n");
                fflush(stdout);
            } else if (!overflow && !strcmp(command,"gps")) {
                uint8_t bytes[sizeof(uart_trace)];uint32_t count;
                portENTER_CRITICAL(&trace_mux);count=uart_trace_count;
                size_t n=count<sizeof(bytes)?count:sizeof(bytes);
                for (size_t i=0;i<n;++i) bytes[i]=uart_trace[(count-(uint32_t)n+i)%sizeof(bytes)];
                portEXIT_CRITICAL(&trace_mux);
                printf("GPS UART hex:");for (size_t i=0;i<n;++i) printf(" %02x",bytes[i]);
                printf("\nGPS UART ASCII: ");for (size_t i=0;i<n;++i) putchar(bytes[i]>=32&&bytes[i]<=126?bytes[i]:'.');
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
void app_main(void) {
    p4_ota_init();
    state_mutex = xSemaphoreCreateMutex();status_mutex=xSemaphoreCreateMutex();assert(state_mutex&&status_mutex);
    start_timers();
    assert(xTaskCreate(timing_task, "pps", 4096, NULL, 18, NULL) == pdPASS);
    start_rtc(); start_gnss();
    assert(xTaskCreate(serial_status_task,"serial-status",8192,NULL,3,NULL)==pdPASS);
    start_ethernet();
    assert(xTaskCreate(ntp_task, "ntp-server", 6144, NULL, 10, NULL) == pdPASS);
    httpd_config_t cfg = HTTPD_DEFAULT_CONFIG(); cfg.stack_size = 8192; cfg.max_open_sockets = 4;
    cfg.lru_purge_enable = true; cfg.recv_wait_timeout = cfg.send_wait_timeout = 3;
    httpd_handle_t http; ESP_ERROR_CHECK(httpd_start(&http, &cfg));
    httpd_uri_t home = {.uri = "/", .method = HTTP_GET, .handler = page_handler};
    httpd_uri_t health = {.uri = "/api/health", .method = HTTP_GET, .handler = health_handler};
    ESP_ERROR_CHECK(httpd_register_uri_handler(http, &home)); ESP_ERROR_CHECK(httpd_register_uri_handler(http, &health));
    ESP_ERROR_CHECK(p4_ota_register(http));
    ESP_LOGI(TAG, "GNSS %s: RX GPIO%d TX GPIO%d PPS GPIO%d; Ethernet only", P4_GNSS_UBX ? "UBX" : "L76K", P4_GPS_RX, P4_GPS_TX, P4_GPS_PPS);
}
