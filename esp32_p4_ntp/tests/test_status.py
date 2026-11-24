"""Compile the actual status formatter; navigation validity must not imply UTC lock."""
import json
from pathlib import Path
import subprocess
import tempfile
root = Path(__file__).resolve().parents[2]
source = (root / 'esp32_p4_ntp/main/main.c').read_text()
format_time = source[source.index('static void format_time('):source.index('static int build_health_body_unlocked(')]
formatter = source[source.index('static int build_health_body_unlocked('):source.index('static int build_health_body(char')]
prelude = r'''
#define _POSIX_C_SOURCE 200809L
#include <stdio.h>
#include <time.h>
#include <math.h>
#include <string.h>
#include "p4_clock.h"
#include "gnss.h"
#include "board.h"
#include "timezone_lookup.h"
#include "generated/timezone_data.h"
#define P4_GNSS_UBX 1
#define portMAX_DELAY 0
static int state_mutex;
static void xSemaphoreTake(int m,int timeout) {(void)m;(void)timeout;}
static void xSemaphoreGive(int m) {(void)m;}
static int gpio_get_level(int pin) {(void)pin;return 1;}
static uint64_t fake_now=5000000000ULL;
static uint64_t now_ns(void) {return fake_now;}
static p4_clock_t clock_state;
static p4_gnss_t gnss_state;
static bool receiver_configured,link_up,ip_ready;
static char ip_address[16]="0.0.0.0";
static uint64_t position_ns,navigation_ns,origin_bound_ns;
static uint32_t queue_drops,ntp_requests,ntp_bad,ntp_limited,ntp_errors,http_requests,http_errors,uart_errors;
static uint32_t uart_rx_bytes,gnss_frames,gnss_utc_messages,config_attempts,config_acks,config_nacks,pps_edges;
static uint32_t gnss_ubx_frames,gnss_nmea_frames;
'''
main = r'''
int main(void) {
 char body[4096];p4_clock_init(&clock_state,1000);
 gnss_state=(p4_gnss_t){.fix=true,.satellites=12,.position_valid=true,.latitude=30,.longitude=-93};
 navigation_ns=position_ns=fake_now-100000000;gnss_nmea_frames=10;
 int n=build_health_body_unlocked(body,sizeof(body));if(n<0||n>=(int)sizeof(body))return 1;puts(body);
 fake_now+=4000000000;build_health_body_unlocked(body,sizeof(body));puts(body);
 for(unsigned i=1;i<=120;++i) {
  p4_clock_pps(&clock_state,(uint64_t)i*1000000000);
  if(!p4_clock_utc(&clock_state,1795000000+i,(uint64_t)i*1000000000+100000000))return 2;
 }
 fake_now=120500000000ULL;navigation_ns=position_ns=fake_now-100000000;receiver_configured=true;
 build_health_body_unlocked(body,sizeof(body));puts(body);
 char small[32];if(build_health_body_unlocked(small,sizeof(small))<(int)sizeof(small))return 3;
 return 0;
}
'''
with tempfile.TemporaryDirectory(prefix='p4-status-') as folder:
    folder = Path(folder)
    unit = folder / 'status.c'
    unit.write_text(prelude + format_time + formatter + main)
    exe = folder / 'status'
    subprocess.run(['cc', '-std=c11', '-Wall', '-Wextra', '-Werror',
                    '-I' + str(root), '-I' + str(root / 'esp32_p4_ntp/main'),
                    str(unit), 'esp32_p4_ntp/main/p4_clock.c', 'esp32_p4_ntp/main/p4_rtc.c',
                    'rtc_holdover.c', 'ntp_uncertainty.c', 'timezone_lookup.c',
                    'generated/timezone_data.c', '-lm', '-o', str(exe)], cwd=root, check=True)
    rows = [json.loads(line) for line in subprocess.check_output([str(exe)], text=True).splitlines()]
    nav, stale, locked = rows
    assert nav['fix'] is True and nav['sats'] == 12
    assert nav['receiver_configured'] is False and nav['synced'] is False
    assert nav['sntp_stratum'] == 16 and nav['utc'] is None
    assert nav['gnss_nmea_frames'] == 10 and nav['gnss_ubx_frames'] == 0
    assert stale['fix'] is False
    assert locked['fix'] is True and locked['clock_state'] == 'LOCKED'
    assert locked['sntp_stratum'] == 1 and locked['sntp_refid'] == 'GPS '
    assert all(r['gps_baud'] == 38400 for r in rows)
print('P4 status: actual C formatter, fresh/stale NMEA fix independent of UTC lock, GPS lock, bounded JSON passed')
