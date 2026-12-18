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
#include <inttypes.h>
#include <time.h>
#include <math.h>
#include <string.h>
#include "p4_clock.h"
#include "p4_net_time.h"
static p4_net_stats_t p4_hwntp_stats(void){return (p4_net_stats_t){.supported=true,.enabled=true,.map_valid=true,.map_bound_ns=2000,.hw_rx=11,.hw_tx=10,.basic=7,.interleaved=4,.fallbacks=2,.faults=1,.queue_drops=3};}
#include "gnss.h"
#include "board.h"
#define P4_GNSS_UBX 1
#define P4_NTP_BROADCAST 1
static uint32_t ntp_broadcast_sent=4,ntp_broadcast_errors=1;
typedef struct {const char *version;} esp_app_desc_t;
static const esp_app_desc_t *esp_app_get_description(void){static const esp_app_desc_t d={"0.11.0"};return &d;}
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
static uint32_t signal_reports=246,signal_drops;
static uint32_t signal_read_errors,signal_bound_errors,signal_queue_errors,signal_lag_max,signal_compensated;
static uint32_t uart_stamp_faults;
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
 gnss_diagnostics.nav_dop_ns=fake_now-100000000;
 gnss_diagnostics.nav_dop=(ubx_nav_dop_t){.pdop_100=178,.hdop_100=95,.vdop_100=150,.tdop_100=83};
 int n=build_health_body_unlocked(body,sizeof(body));if(n<0||n>=(int)sizeof(body))return 1;puts(body);
 fake_now+=4900000000ULL;
 gnss_state.fix=false;
 navigation_ns=position_ns=fake_now-100000000;
 build_health_body_unlocked(body,sizeof(body));puts(body);
 fake_now+=2000000000ULL;build_health_body_unlocked(body,sizeof(body));puts(body);
 gnss_state.fix=true;
 for(unsigned i=1;i<=120;++i) {
  p4_clock_pps(&clock_state,(uint64_t)i*1000000000);
  if(!p4_clock_utc(&clock_state,1795000000+i,(uint64_t)i*1000000000+100000000))return 2;
 }
 fake_now=120500000000ULL;navigation_ns=position_ns=fake_now-100000000;receiver_configured=true;
 gnss_diagnostics.dop_valid=true;gnss_diagnostics.pdop=1.8;gnss_diagnostics.dop_ns=navigation_ns;
 build_health_body_unlocked(body,sizeof(body));puts(body);
 clock_state.rtc.present=clock_state.rtc.calendar_valid=clock_state.rtc.epoch_valid=true;
 clock_state.rtc.calendar_ns=clock_state.rtc.edge_ns=clock_state.rtc.reference_ns=120400000000ULL;
 clock_state.rtc.period_ns=1000000000;clock_state.rtc.epoch_s=clock_state.rtc.reference_s=1795000120;
 clock_state.rtc.fraction_ns=400000000;clock_state.rtc.capture_bound_ns=62000;
 clock_state.rtc.signal.valid=true;clock_state.rtc.signal.last_ns=120400000000ULL;
 clock_state.rtc.signal.frequency_error_ppm=1.25;clock_state.rtc.signal.uncertainty_ppm=2.0;
 clock_state.rtc.alignment.qualified=true;clock_state.rtc.alignment.sample_count=32;
 clock_state.trusted_ns=clock_state.message_ns=0;
 build_health_body_unlocked(body,sizeof(body));puts(body);
 gnss_diagnostics.pulse_ns=fake_now;gnss_diagnostics.pulse.flags=27;
 build_health_body_unlocked(body,sizeof(body));puts(body);
 p4_clock_init(&clock_state,1000);
 for(unsigned i=1;i<=3000;++i){uint64_t edge=(uint64_t)i*999972300ULL;
  p4_clock_pps(&clock_state,edge);if(!p4_clock_utc(&clock_state,1795000000+i,edge+100000000))return 4;}
 fake_now=3000ULL*999972300ULL+500000000;navigation_ns=position_ns=fake_now-100000000;
 n=build_health_body_unlocked(body,sizeof(body));if(n<0||n>=(int)sizeof(body))return 5;puts(body);
 fake_now+=4000000000ULL;build_health_body_unlocked(body,sizeof(body));puts(body);
 char small[32];if(build_health_body_unlocked(small,sizeof(small))<(int)sizeof(small))return 3;
 return 0;
}
'''
with tempfile.TemporaryDirectory(prefix='p4-status-') as folder:
    folder = Path(folder)
    unit = folder / 'status.c'
    unit.write_text(prelude + format_time + formatter + main)
    exe = folder / 'status'
    subprocess.run(['cc', '-DRTC_32K_HOST_TEST=1', '-DRTC_32KHZ_GPIO=2', '-std=c11', '-Wall', '-Wextra', '-Werror',
                    '-I' + str(root), '-I' + str(root / 'esp32_p4_ntp/main'),
                    str(unit), 'esp32_p4_ntp/main/p4_clock.c', 'esp32_p4_ntp/main/p4_stability.c', 'esp32_p4_ntp/main/p4_phase.c', 'esp32_p4_ntp/main/p4_regression.c', 'esp32_p4_ntp/main/p4_rtc.c', 'rtc_32k.c',
                    'rtc_holdover.c', 'ntp_uncertainty.c',
                    'esp32_p4_ntp/main/gnss.c', 'ubx.c',
                    '-lm', '-o', str(exe)], cwd=root, check=True)
    rows = [json.loads(line) for line in subprocess.check_output([str(exe)], text=True).splitlines()]
    assert all("local_time" not in row and "timezone_name" not in row for row in rows)
    nav, between, stale, locked, holdover, unavailable, stable, expired = rows
    assert nav['dop_valid'] and nav['hdop_valid'] and nav['vdop_valid'] and nav['tdop_valid']
    assert [nav[k] for k in ('pdop','hdop','vdop','tdop')]==[1.78,.95,1.5,.83]
    assert not between['fix']
    assert all(between[k] for k in ('dop_valid','hdop_valid','vdop_valid','tdop_valid'))
    assert [between[k] for k in ('pdop','hdop','vdop','tdop')]==[1.78,.95,1.5,.83]
    assert not any(stale[k] for k in ('dop_valid','hdop_valid','vdop_valid','tdop_valid'))
    assert locked['dop_valid'] and locked['pdop']==1.8
    assert not any(locked[k] for k in ('hdop_valid','vdop_valid','tdop_valid'))
    assert all(r['ntp_broadcast_sent']==4 and r['ntp_broadcast_errors']==1 for r in rows)
    assert nav['rtc_trim_test_ppm'] is None and nav['rtc_trim_test_uncertainty_ppm'] is None
    assert nav['rtc_aging_enabled'] is True and nav['rtc_aging_pending'] is False
    assert nav['rtc_aging_failed'] is False and nav['rtc_aging_adjustments']==nav['rtc_aging_failures']==0
    assert holdover['rtc_trim_test_ready'] is False and holdover['rtc_trim_test_candidate_delta']==0
    assert nav['stability_adev_ppb']==[None]*4
    assert not nav['regression_ready'] and nav['regression_rate_sigma_ppb'] is None
    assert stable['regression_ready'] and stable['regression_fit_samples']==64
    assert stable['frequency_period_ns']==999972300
    assert stable['regression_rate_sigma_ppb']>0
    assert not expired['regression_ready'] and expired['regression_fit_samples']==0
    assert locked['stability_adev_ppb'][:2]==[0,0] and locked['stability_adev_ppb'][2:]==[None,None]
    assert stable['stability_tau_s']==[1,10,100,1000] and stable['stability_adev_ppb']==[0]*4
    assert stable['stability_reference']=='LOCAL_TIMER_VS_GPS_PPS'
    assert stable['frequency_source']=='REGRESSION'
    assert expired['stability_adev_ppb']==[None]*4 and expired['frequency_source']=='UNQUALIFIED'
    assert expired['stability_window_s']==0
    assert unavailable['pps_qerr_state']=='RECEIVER_INVALID'
    assert stale['pps_qerr_state']=='NO_DATA'
    assert unavailable['rtc_counter_irq_priority']==3
    assert unavailable['rtc_counter_bound_rejections']==0
    assert nav['version']=='0.11.0'
    assert nav['pps_qerr_active'] is False and nav['pps_qerr_applied']==0
    assert nav['ntp_map_samples']==0
    assert nav['tim_tp_valid'] is True and nav['tim_tp_qerr_ps'] == -1234
    assert nav['satellite_details_valid'] is True and nav['satellites_visible'] == 24
    assert stale['tim_tp_valid'] is False
    assert nav['fix'] is True and nav['sats'] == 12
    assert nav['receiver_configured'] is False and nav['synced'] is False
    assert nav['sntp_stratum'] == 16 and nav['utc'] is None
    assert nav['gnss_nmea_frames'] == 10 and nav['gnss_ubx_frames'] == 0
    assert stale['fix'] is False
    assert nav['gnss_time_locked'] is False
    assert stale['position_valid'] is False
    assert between['fix'] is False and between['position_valid'] is False
    assert locked['fix'] is True and locked['clock_state'] == 'LOCKED'
    assert locked['gnss_time_locked'] is True
    assert holdover['gnss_time_locked'] is False
    assert locked['frequency_source']=='REGRESSION' and locked['regression_ready']
    assert locked['frequency_period_ns']==locked['pps_period_ns']
    assert locked['gnss_association_learned'] is True
    assert locked['gnss_association_window_us'] == 25000
    assert locked['gnss_latency_us'] == 100000
    assert locked['satellite_details_valid'] is False
    assert locked['tim_tp_valid'] is False
    assert holdover['clock_state']=='HOLDOVER' and holdover['sntp_stratum']==2
    assert holdover['frequency_source']=='RTC_HOLDOVER' and not holdover['regression_ready']
    assert holdover['rtc_qualified'] and holdover['rtc_32k_epoch_valid']
    assert holdover['rtc_sqw_present'] is False and holdover['rtc_phase_qualified'] is False
    assert holdover['rtc_32k_capture_bound_ns']==62000
    assert holdover['rtc_32k_alignment_samples']==32 and holdover['rtc_32k_epoch_fraction_ns']==400000000
    assert locked['sntp_stratum'] == 1 and locked['sntp_refid'] == 'GPS '
    assert all(r['gps_baud'] == 38400 for r in rows)
    for r in rows:
        assert r['rtc_sqw_gpio']==-1 and r['rtc_32k_gpio']==2 and r['rtc_sqw_edges']==0
        assert r['rtc_sqw_pin_level']==-1 and r['rtc_sqw_queue_drops']==0
        assert r['rtc_input']=='32KHZ' and r['rtc_32k_reports']==246
        assert r['rtc_32k_queue_drops']==0 and r['rtc_32k_pin_level']==1
        assert r['ntp_hw_supported'] is True and r['ntp_hw_enabled'] is True and r['ntp_clock_map_valid'] is True
        assert r['ntp_clock_map_bound_ns'] == 2000
        assert [r[k] for k in ['ntp_hw_rx','ntp_hw_tx','ntp_basic','ntp_interleaved',
                               'ntp_timestamp_fallbacks','ntp_timestamp_faults','ntp_raw_queue_drops']] == [11,10,7,4,2,1,3]
print('P4 status: actual C formatter, fresh/stale NMEA fix independent of UTC lock, GPS lock, bounded JSON passed')

assert locked['pps_phase_active'] is True
assert stable['pps_phase_active'] is True
assert expired['pps_phase_active'] is False
assert abs(stable['pps_phase_displacement_ns']) < 10
