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
#include "p4_net_time.h"
static p4_net_stats_t p4_hwntp_stats(void){return (p4_net_stats_t){.supported=true,.enabled=true,.map_valid=true,.map_bound_ns=2000,.hw_rx=11,.hw_tx=10,.basic=7,.interleaved=4,.fallbacks=2,.faults=1,.queue_drops=3};}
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
static p4_gnss_diagnostics_t gnss_diagnostics;
static bool receiver_configured,link_up,ip_ready;
static char ip_address[16]="0.0.0.0";
static uint64_t position_ns,navigation_ns,origin_bound_ns;
static uint32_t queue_drops,ntp_requests,ntp_bad,ntp_limited,ntp_errors,http_requests,http_errors,uart_errors;
static uint32_t uart_rx_bytes,gnss_frames,gnss_utc_messages,config_attempts,config_acks,config_nacks,pps_edges;
static uint32_t gnss_ubx_frames,gnss_nmea_frames;
static uint32_t uart_fifo_overflows,uart_buffer_overflows,uart_frame_errors,uart_parity_errors;
'''
main = r'''
int main(void) {
 char body[8192];p4_clock_init(&clock_state,1000);
 gnss_state=(p4_gnss_t){.fix=true,.satellites=12,.position_valid=true,.latitude=30,.longitude=-93};
 navigation_ns=position_ns=fake_now-100000000;gnss_nmea_frames=10;
 gnss_diagnostics.satellite_valid=true;gnss_diagnostics.satellite_ns=fake_now-100000000;
 gnss_diagnostics.satellites=(ubx_nav_sat_summary_t){.total=24,.used=12,.gps_total=8,.gps_used=4};
 gnss_diagnostics.pulse_valid=true;gnss_diagnostics.pulse_ns=fake_now-100000000;
 gnss_diagnostics.pulse.q_err=-1234;gnss_diagnostics.tim_tp_messages=6;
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
                    str(unit), 'esp32_p4_ntp/main/p4_clock.c', 'esp32_p4_ntp/main/p4_learning.c', 'esp32_p4_ntp/main/p4_rtc.c',
                    'rtc_holdover.c', 'ntp_uncertainty.c', 'timezone_lookup.c',
                    'esp32_p4_ntp/main/gnss.c', 'ubx.c',
                    'generated/timezone_data.c', '-lm', '-o', str(exe)], cwd=root, check=True)
    rows = [json.loads(line) for line in subprocess.check_output([str(exe)], text=True).splitlines()]
    nav, stale, locked = rows
    assert nav['tim_tp_valid'] is True and nav['tim_tp_qerr_ps'] == -1234
    assert nav['satellite_details_valid'] is True and nav['satellites_visible'] == 24
    assert stale['tim_tp_valid'] is False
    assert nav['fix'] is True and nav['sats'] == 12
    assert nav['receiver_configured'] is False and nav['synced'] is False
    assert nav['sntp_stratum'] == 16 and nav['utc'] is None
    assert nav['gnss_nmea_frames'] == 10 and nav['gnss_ubx_frames'] == 0
    assert stale['fix'] is False
    assert locked['fix'] is True and locked['clock_state'] == 'LOCKED'
    assert locked['learning_mode']=='TRAINING' and locked['learning_active'] is False
    assert locked['learning_blocks'] > 0 and locked['learning_validation_samples']==0
    assert locked['ab_alpha_shift']==3 and locked['ab_beta_shift']==6
    assert locked['ab_period_ns']==locked['pps_period_ns']
    assert locked['gnss_association_learned'] is True
    assert locked['gnss_association_window_us'] == 25000
    assert locked['gnss_latency_us'] == 100000
    assert locked['satellite_details_valid'] is False
    assert locked['tim_tp_valid'] is False
    assert locked['sntp_stratum'] == 1 and locked['sntp_refid'] == 'GPS '
    assert all(r['gps_baud'] == 38400 for r in rows)
    for r in rows:
        assert r['ntp_hw_supported'] is True and r['ntp_hw_enabled'] is True and r['ntp_clock_map_valid'] is True
        assert r['ntp_clock_map_bound_ns'] == 2000
        assert [r[k] for k in ['ntp_hw_rx','ntp_hw_tx','ntp_basic','ntp_interleaved',
                               'ntp_timestamp_fallbacks','ntp_timestamp_faults','ntp_raw_queue_drops']] == [11,10,7,4,2,1,3]
print('P4 status: actual C formatter, fresh/stale NMEA fix independent of UTC lock, GPS lock, bounded JSON passed')
