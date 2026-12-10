"""Run the actual embedded dashboard script against healthy/stale fixtures."""
import ast
import json
import pathlib
import re
import subprocess

page = pathlib.Path("esp32_p4_ntp/main/dashboard.html").read_text()
script = page.split("<script>", 1)[1].split("</script>", 1)[0]
ids = re.findall(r"id=([a-z][a-z0-9]*)", page)
harness = r'''
const vm=require('node:vm'),assert=require('node:assert/strict');
const elements=Object.fromEntries(IDS.map(id=>[id,{textContent:'',className:'',hidden:false,attributes:{},setAttribute(k,v){this.attributes[k]=v}}]));
let fail=false,timers=new Map(),counter=0;
const data={stability_adev_ppb:[50.123,5.25,null,null],stability_terms:[118,100,0,0],stability_window_s:119,frequency_source:'BASELINE',adaptive_validation_samples:110,adaptive_baseline_rmse_ns:42,adaptive_slow_rmse_ns:40,adaptive_fast_rmse_ns:50,adaptive_correction_ns:0,adaptive_guard_rejections:0,adaptive_switches:0,rtc_capture_faults:0,ntp_timestamp_faults:0,ntp_send_errors:0,uart_errors:0,uptime_s:3600,pps_sequence:3600,rtc_frequency_valid:true,rtc_frequency_error_ppm:-0.429,ab_period_ns:999972300,ab_innovation_ns:26,ab_mad_ns:0,ntp_clock_map_bound_ns:1700,clock_state:'LOCKED',discipline_mode:'TRACKING',ab_servo_valid:true,ab_alpha_shift:3,ab_beta_shift:6,learning_mode:'VALIDATING',learning_blocks:8,learning_validation_samples:10,learning_ml_rmse_ns:100,learning_ab_rmse_ns:200,learning_correction_ns:0,gnss:'UBX',version:'0.2.0',utc:'2026-11-18T12:00:00',local_time:'2026-11-18T06:00:00',
 clock_uncertainty_us:105.3,fix:true,sats:12,pps:true,timezone_name:'America/Chicago',timezone_data_version:'2026e',
 timezone_boundary_version:'2026f',ethernet_link:true,ip:'10.0.0.2',ntp_requests:10,pps_capture_faults:0,queue_drops:0,rtc_32k_gpio:2,rtc_32k_reports:246,rtc_32k_pin_level:1,rtc_32k_epoch_valid:true,rtc_32k_alignment_samples:32,sntp_stratum:1,sntp_refid:'GPS ',satellite_details_valid:true,satellite_constellations_valid:true,satellite_used_valid:true,satellites_visible:20,satellites_used:12,gps_visible:8,gps_used:5,gnss_association_learned:true,gnss_association_window_us:25000,gnss_latency_us:100000,uncertainty_capture_ns:2000,uncertainty_total_ns:105300,rtc_present:true,rtc_osf:false,rtc_qualified:true,rtc_32k_present:true,rtc_32k_qualified:true,rtc_32k_samples:4,rtc_32k_hz:32768,ntp_map_samples:32,ntp_map_rejected:0,ntp_map_resets:1,ntp_map_residual_ns:80,pps_qerr_active:false,pps_qerr_state:'RECEIVER_INVALID',rtc_counter_max_lag_cycles:3,rtc_counter_compensated_reports:1,rtc_counter_read_errors:0,rtc_counter_bound_rejections:0,rtc_counter_queue_overflows:0,ntp_hw_enabled:true,ntp_clock_map_valid:true,ntp_hw_rx:11,ntp_hw_tx:10,ntp_interleaved:4};
const context={document:{hidden:false,body:{className:'stale'},getElementById:id=>{assert(elements[id],id);return elements[id]}},AbortController,
 fetch:async()=>({ok:!fail,status:fail?503:200,json:async()=>data}),
 setTimeout:(f,t)=>{timers.set(++counter,{f,t});return counter},clearTimeout:id=>timers.delete(id)};
vm.createContext(context);vm.runInContext(SCRIPT,context);
(async()=>{
 await new Promise(r=>setImmediate(r));
 assert.equal(elements.overviewstate.textContent,'GPS locked');
 assert.equal(elements.tdop.textContent,'Unavailable');
 Object.assign(data,{dop_valid:true,hdop_valid:true,vdop_valid:true,tdop_valid:true,pdop:1.78,hdop:.95,vdop:1.5,tdop:.83});
 timers.clear();await context.poll();
 assert.equal(elements.dop.textContent,'1.78 / 0.95 / 1.50');
 assert.equal(elements.tdop.textContent,'0.83');
 data.tdop_valid=false;timers.clear();await context.poll();assert.equal(elements.tdop.textContent,'Unavailable');
 assert.equal(elements.adev0.textContent,'50.123');assert.equal(elements.adevunit0.textContent,'ppb');assert.equal(elements.adev1.textContent,'5.250');assert.equal(elements.adev2.textContent,'Warming');assert.match(elements.adevterms2.textContent,/231 s/);
 timers.clear();data.frequency_source='ADAPTIVE_SLOW';await context.poll();assert.equal(elements.disciplinebadge.textContent,'Adaptive · smooth');
 timers.clear();data.frequency_source='ADAPTIVE_FAST';await context.poll();assert.equal(elements.disciplinebadge.textContent,'Adaptive · track');
 timers.clear();data.frequency_source='BASELINE';data.stability_adev_ppb[2]=0;data.stability_terms[2]=40;await context.poll();assert.equal(elements.adev2.textContent,'0.000');
 assert.equal(elements.rawppm.textContent,'-27.700');
 assert.equal(elements.rtcppm.textContent,'-0.429');
 assert.match(elements.rawppb.textContent,/-27700 ppb.*corrected/);
 assert.equal(elements.backupvalue.textContent,'Ready');
 assert.match(elements.stamps.textContent,/MAC mapping ready.*RX 11.*TX 10.*4 interleaved/);
 assert.equal(elements.counterreports.textContent,'GPIO2 / 246 reports / level 1');
 assert.equal(elements.phase.textContent,'Qualified');
 assert.equal(elements.mapfit.textContent,'32 / 80.0 ns');
 assert.equal(elements.qerr.textContent,'Receiver reports correction unavailable');
 assert.equal(elements.counterlag.textContent,'3 cycles / 1');
 assert.equal(elements.countererrors.textContent,'0 / 0 / 0');
 for(const [state,expected] of [['NO_DATA','No fresh TIM-TP data'],['NON_UTC','Pulse time base is not UTC'],['PULSE_UNLOCKED','Waiting for GPS-locked pulse'],['NOT_APPLICABLE','Not applicable to this receiver']]){timers.clear();data.pps_qerr_state=state;await context.poll();assert.equal(elements.qerr.textContent,expected)}
 timers.clear();data.pps_qerr_active=true;data.pps_qerr_correction_ns=-100;data.pps_qerr_applied=12;await context.poll();assert.equal(elements.qerr.textContent,'-100 ns · 12 applied');data.pps_qerr_active=false;
 assert.equal(elements.signal.textContent,'4 blocks / 32768.000 Hz');
 assert.equal(elements.visible.textContent,'20 / 12');
 assert.match(elements.window.textContent,/25.0 ms.*learned/);
 assert.equal(elements.ucapture.textContent,'2.0 µs');
 assert.equal(elements.gpssats.textContent,'8 / 5');
 timers.clear();data.pps_phase_active=true;data.pps_phase_residual_ns=120;data.pps_phase_displacement_ns=110;data.pps_phase_frequency_trim_ppb=-2.5;data.pps_phase_rejected=1;data.pps_phase_reacquisitions=0;await context.poll();
 assert.equal(elements.phasefilter.textContent,'Tracking · 16 s smoothing');
 assert.equal(elements.phaseresidual.textContent,'120 / 110 ns');
 assert.equal(elements.phasetrim.textContent,'-2.50 ppb');
 assert.equal(elements.phaseguards.textContent,'1 / 0');
 assert.equal(elements.learnmode.textContent,'VALIDATING');
 assert.equal(elements.servogains.textContent,'1/8 / 1/64');
 assert.equal(elements.learnerror.textContent,'100.0 / 200.0 ns');
 assert.equal(elements.utc.textContent,data.utc);assert.equal(elements.local.textContent,data.local_time);
 assert.match(elements.tz.textContent,/2026f/);assert.match(elements.rtc.textContent,/Qualified.*qualified/);assert.equal(timers.size,1);
 timers.clear();data.pps_sequence++;data.uptime_s+=2;await context.poll();assert.match(elements.uncertaintyline.attributes.d,/L/);
 timers.clear();data.pps_sequence++;data.uptime_s+=10;await context.poll();assert.equal((elements.uncertaintyline.attributes.d.match(/M/g)||[]).length,2);
 timers.clear();data.rtc_capture_faults=1;await context.poll();assert.match(elements.notice.textContent,/RTC capture/);
 timers.clear();data.uptime_s=1;data.pps_sequence=1;data.rtc_capture_faults=0;await context.poll();assert.equal(elements.notice.hidden,true);
 timers.clear();data.rtc_32k_samples=0;data.rtc_32k_qualified=false;await context.poll();assert.equal(elements.signal.textContent,'0 blocks / learning frequency');
 timers.clear();data.learning_mode='ACTIVE';data.learning_active=true;data.learning_correction_ns=125;await context.poll();assert.equal(elements.learnmode.textContent,'ACTIVE');assert.equal(elements.learncorrection.textContent,'125.0 ns/second');
 timers.clear();data.clock_state='HOLDOVER';await context.poll();assert.match(elements.status.textContent,/HOLDOVER/);assert.equal(elements.adev0.textContent,'—');assert.equal(elements.adevunit0.textContent,'');
 const beforeHoldover=vm.runInContext('history.length',context);timers.clear();data.uptime_s+=2;data.clock_uncertainty_us=210;await context.poll();assert.equal(vm.runInContext('history.length',context),beforeHoldover+1);assert.equal(elements.uncertaintyvalue.textContent,'210.0');assert.equal(elements.learnmode.textContent,'Waiting for qualified GPS/PPS');assert.equal(elements.ucapture.textContent,'Unavailable for this source');assert.equal(elements.utotal.textContent,'105.3 µs');
 data.clock_uncertainty_us=105.3;timers.clear();data.rtc_osf=true;await context.poll();assert.match(elements.rtc.textContent,/Oscillator stopped/);
 timers.clear();data.rtc_present=false;await context.poll();assert.equal(elements.rtc.textContent,'Not connected');
 timers.clear();fail=true;await context.poll();assert.match(elements.status.textContent,/historical/);assert.equal(timers.size,1);
 assert.equal(context.document.body.className,'stale');
 assert.equal(elements.overviewstate.textContent,'Telemetry unavailable');assert.equal(elements.syncbadge.textContent,'Historical snapshot');
 assert.equal([...timers.values()][0].t,4000);
 timers.clear();fail=false;data.utc=null;data.local_time=null;data.clock_state='UNSYNCED';data.clock_uncertainty_us=null;
 data.ethernet_link=false;data.fix=false;data.pps=false;data.ntp_clock_map_valid=false;await context.poll();
 assert.equal(elements.utc.textContent,'Unqualified');assert.equal(elements.error.textContent,'Unqualified');
 assert.equal(elements.stamps.textContent,'Software fallback');assert.equal(elements.eth.textContent,'Link down');assert.equal(timers.size,1);
 console.log('P4 dashboard: actual embedded JS, healthy/unsynced/offline states, timezone and one polling timer passed');
})().catch(e=>{console.error(e);process.exitCode=1});
'''.replace("IDS", json.dumps(ids)).replace("SCRIPT", json.dumps(script))
subprocess.run(["node", "-e", harness], check=True)

dropout_script = re.findall(r"<script>(.*?)</script>", page, re.S)[-1]
dropout_test = r'''
const assert=require('node:assert/strict'),vm=require('node:vm');
const elements=Object.fromEntries(IDS.map(id=>[id,{disabled:false,textContent:''}]));
let requests=[],data={state:'idle',duration_s:0,samples:0,models:null};
const key='a'.repeat(64);
const context={
 document:{hidden:false,getElementById:id=>elements[id]},AbortController,
 put:(id,v)=>elements[id].textContent=v,num:n=>n.toFixed(1),
 setTimeout:()=>0,clearTimeout:()=>{},
 fetch:async(url,opts)=>{
  requests.push([url,opts]);
  return {ok:true,json:async()=>data};
 }
};
const tick=()=>new Promise(resolve=>setImmediate(resolve));
vm.runInNewContext(SCRIPT,context);
(async()=>{
 elements.dropout.open=true;
 elements.dropout.ontoggle();await tick();
 assert.equal(requests[0][0],'/api/dropout');
 assert.equal(elements.dropoutcancel.disabled,true);
 data={state:'running',duration_s:60,samples:1,
  models:{pll:{rms_ns:6,peak_ns:6,latest_ns:-6},
   kalman:{rms_ns:4,peak_ns:4,latest_ns:4},
   regression:{rms_ns:2,peak_ns:2,latest_ns:-2,covered:1,latest_bound_ns:301}}};
 elements.dropoutkey.value=key;elements.dropoutseconds.value='60';
 elements.dropoutform.onsubmit({preventDefault(){},submitter:elements.dropoutstart});await tick();
 assert.equal(requests[1][0],'/api/dropout?seconds=60');
 assert.equal(requests[1][1].headers['X-Update-Key'],key);
 assert.equal(elements.dropoutkey.value,'');
 assert.equal(elements.dropoutstart.disabled,true);
 assert.equal(elements.dropoutregressionlatest.textContent,'-2.0');
 assert.match(elements.dropoutcoverage.textContent,/covered 1 of 1/);
 data.state='cancelled';elements.dropoutkey.value=key;
 elements.dropoutform.onsubmit({preventDefault(){},submitter:elements.dropoutcancel});await tick();
 assert.equal(requests[2][0],'/api/dropout?action=cancel');
 assert.equal(elements.dropoutcancel.disabled,true);
 assert.match(elements.dropoutstatus.textContent,/Cancelled/);
 console.log('P4 dropout dashboard: authenticated start and cancel, progress and results passed');
})().catch(e=>{console.error(e);process.exitCode=1});
'''.replace("IDS", json.dumps(ids)).replace("SCRIPT", json.dumps(dropout_script))
subprocess.run(["node", "-e", dropout_test], check=True)
