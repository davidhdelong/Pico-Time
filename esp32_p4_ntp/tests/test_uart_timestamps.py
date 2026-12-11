"""Exercise the firmware's ISR-to-parser batch timestamp path with IDF stubs."""

from pathlib import Path
import subprocess
import tempfile

root = Path(__file__).resolve().parents[2]
main = (root / 'esp32_p4_ntp/main/main.c').read_text()
adapter = main[main.index('static void IRAM_ATTR stamp_uart_rx('):main.index('static void gnss_task(')]
limits = main[main.index('enum { UART_BATCH_DEPTH'):].splitlines()[0]
harness = r'''
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#define IRAM_ATTR
#define ESP_ERROR_CHECK(x) assert((x) == 0)
#define P4_GNSS_UBX 1
#define P4_UBX_BAUD 38400
#define UART_NUM_1 1
#define pdTRUE 1
#define pdFALSE 0
#define pdMS_TO_TICKS(x) (x)
typedef int uart_port_t;
typedef int uart_select_notif_t;
typedef int BaseType_t;
enum { UART_SELECT_READ_NOTIF, UART_SELECT_WRITE_NOTIF };
enum { UART_DATA, UART_FIFO_OVF, UART_BUFFER_FULL, UART_FRAME_ERR, UART_PARITY_ERR };
typedef struct { int type; unsigned size; bool timeout_flag; } uart_event_t;
static int uart_queue = 1, uart_stamps = 2;
static unsigned uart_fifo_overflows, uart_buffer_overflows, uart_frame_errors, uart_parity_errors;
static unsigned uart_stamp_faults;
enum { BRIDGE_NORMAL, BRIDGE_ACTIVE };
static unsigned gnss_bridge;
static bool uart_stamp_lost, has_stamp, has_event, full, short_read, rx_enabled = true;
static uint64_t fake_now, queued_stamp;
static uart_event_t queued_event;
static unsigned flushes;
static uint64_t now_ns(void) { return fake_now; }
static unsigned uxQueueMessagesWaitingFromISR(int queue) { assert(queue == uart_queue); return full ? 64 : has_event; }
static int xQueueSendFromISR(int queue, const uint64_t *stamp, BaseType_t *wake) {
    assert(queue == uart_stamps && wake);
    if (has_stamp) return pdFALSE;
    queued_stamp = *stamp;
    has_stamp = true;
    return pdTRUE;
}
static int xQueueReceive(int queue, void *out, int timeout) {
    (void)timeout;
    if (queue == uart_queue && has_event) {
        *(uart_event_t *)out = queued_event;
        has_event = false;
        return pdTRUE;
    }
    if (queue == uart_stamps && has_stamp) {
        *(uint64_t *)out = queued_stamp;
        has_stamp = false;
        return pdTRUE;
    }
    return pdFALSE;
}
static void xQueueReset(int queue) {
    assert(!rx_enabled);
    if (queue == uart_stamps) has_stamp = false;
    if (queue == uart_queue) has_event = false;
}
static int uart_disable_rx_intr(int port) { assert(port == UART_NUM_1); rx_enabled = false; return 0; }
static int uart_enable_rx_intr(int port) { assert(port == UART_NUM_1); rx_enabled = true; return 0; }
static int uart_flush_input(int port) { assert(!rx_enabled && port == UART_NUM_1); ++flushes; return 0; }
static int uart_read_bytes(int port, uint8_t *data, int length, int delay) {
    assert(port == UART_NUM_1 && delay == 0);
    for (int i = 0; i < length; ++i) data[i] = 0xb5 + i;
    return short_read ? length - 1 : length;
}
'''
cases = r'''
int main(void) {
    uint8_t byte;
    uint64_t at;
    BaseType_t wake = 0;
    uart_batch_t batch = {0};
    const uint64_t char_ns = (10000000000ULL + P4_UBX_BAUD / 2) / P4_UBX_BAUD;
    fake_now = 1000000000;
    stamp_uart_rx(UART_NUM_1, UART_SELECT_WRITE_NOTIF, &wake);
    assert(!has_stamp);
    stamp_uart_rx(UART_NUM_1, UART_SELECT_READ_NOTIF, &wake);
    queued_event = (uart_event_t){.type=UART_DATA,.size=3,.timeout_flag=true};
    has_event = true;
    uint64_t last = fake_now - UART_IDLE_SYMBOLS * char_ns;
    fake_now += 200000000; /* Task backlog does not shift the UART timestamps. */
    for (unsigned i=0; i<3; ++i) {
        assert(stamped_uart_byte(&batch, &byte, &at) == 1);
        assert(byte == 0xb5 + i && at == last - (2 - i) * char_ns);
    }
    assert(stamped_uart_byte(&batch, &byte, &at) == 0);
    has_event = true; /* Missing stamp must stop parsing and flush both queues. */
    assert(stamped_uart_byte(&batch, &byte, &at) == -1);
    assert(flushes == 1 && uart_stamp_faults == 1 && rx_enabled);
    full = true;
    stamp_uart_rx(UART_NUM_1, UART_SELECT_READ_NOTIF, &wake);
    assert(stamped_uart_byte(&batch, &byte, &at) == -1);
    assert(flushes == 2 && uart_stamp_faults == 2);
    full = false;
    stamp_uart_rx(UART_NUM_1, UART_SELECT_READ_NOTIF, &wake);
    has_event = true;
    short_read = true;
    assert(stamped_uart_byte(&batch, &byte, &at) == -1);
    assert(flushes == 3 && uart_stamp_faults == 3);
    queued_event.type = UART_FIFO_OVF;
    has_event = true;
    assert(stamped_uart_byte(&batch, &byte, &at) == -1);
    assert(uart_fifo_overflows == 1);
    puts("P4 UART ISR batch timestamp, task backlog, queue mismatch, short read and recovery passed");
}
'''
with tempfile.TemporaryDirectory(prefix='p4-uart-stamps-') as work:
    source = Path(work) / 'check.c'
    target = Path(work) / 'check'
    source.write_text(harness + limits + '\n' + adapter + cases)
    subprocess.run(['cc', '-std=c11', '-Wall', '-Wextra', '-Werror',
                    str(source), '-o', str(target)], check=True)
    subprocess.run([str(target)], check=True)
