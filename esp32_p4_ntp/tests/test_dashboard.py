"""Run the actual embedded dashboard script against healthy/stale fixtures."""
import ast
import json
import pathlib
import re
import subprocess

s = pathlib.Path("esp32_p4_ntp/main/main.c").read_text()
literal = s.split("static const char *dashboard =", 1)[1].split("\n\nstatic uint64_t IRAM_ATTR now_ns", 1)[0]
page = "".join(ast.literal_eval(x) for x in re.findall(r'"(?:[^"\\]|\\.)*"', literal))
script = page.split("<script>", 1)[1].split("</script>", 1)[0]
ids = re.findall(r"id=([a-z]+)", page)
harness = r'''
const vm=require('node:vm'),assert=require('node:assert/strict');
const elements=Object.fromEntries(IDS.map(id=>[id,{textContent:''}]));
let fail=false,timers=new Map(),counter=0;
const data={clock_state:'LOCKED',discipline_mode:'TRACKING',ab_servo_valid:true,ab_alpha_shift:3,ab_beta_shift:6,learning_mode:'VALIDATING',learning_blocks:8,learning_validation_samples:10,learning_ml_rmse_ns:100,learning_ab_rmse_ns:200,learning_correction_ns:0,gnss:'UBX',version:'0.2.0',utc:'2026-11-18T12:00:00',local_time:'2026-11-18T06:00:00',
 clock_uncertainty_us:105.3,fix:true,sats:12,pps:true,timezone_name:'America/Chicago',timezone_data_version:'2026e',
 timezone_boundary_version:'2026f',ethernet_link:true,ip:'10.0.0.2',ntp_requests:10,pps_capture_faults:0,queue_drops:0,sntp_stratum:1,sntp_refid:'GPS ',satellite_details_valid:true,satellite_constellations_valid:true,satellite_used_valid:true,satellites_visible:20,satellites_used:12,gps_visible:8,gps_used:5,gnss_association_learned:true,gnss_association_window_us:25000,gnss_latency_us:100000,uncertainty_capture_ns:2000,uncertainty_total_ns:105300,rtc_present:true,rtc_osf:false,rtc_qualified:true,rtc_32k_present:true,rtc_32k_qualified:true,ntp_hw_enabled:true,ntp_clock_map_valid:true,ntp_hw_rx:11,ntp_hw_tx:10,ntp_interleaved:4};
const context={document:{hidden:false,body:{className:'stale'},getElementById:id=>{assert(elements[id],id);return elements[id]}},AbortController,
 fetch:async()=>({ok:!fail,status:fail?503:200,json:async()=>data}),
 setTimeout:(f,t)=>{timers.set(++counter,{f,t});return counter},clearTimeout:id=>timers.delete(id)};
vm.createContext(context);vm.runInContext(SCRIPT,context);
(async()=>{
 await new Promise(r=>setImmediate(r));
 assert.match(elements.stamps.textContent,/MAC mapping ready.*RX 11.*TX 10.*4 interleaved/);
 assert.equal(elements.visible.textContent,'20 / 12');
 assert.match(elements.window.textContent,/25.0 ms.*learned/);
 assert.equal(elements.ucapture.textContent,'2.0 µs');
 assert.equal(elements.gpssats.textContent,'8 / 5');
 assert.equal(elements.learnmode.textContent,'VALIDATING');
 assert.equal(elements.servogains.textContent,'1/8 / 1/64');
 assert.equal(elements.learnerror.textContent,'100.0 / 200.0 ns');
 assert.equal(elements.utc.textContent,data.utc);assert.equal(elements.local.textContent,data.local_time);
 assert.match(elements.tz.textContent,/2026f/);assert.match(elements.rtc.textContent,/Qualified.*qualified/);assert.equal(timers.size,1);
 timers.clear();data.learning_mode='ACTIVE';data.learning_active=true;data.learning_correction_ns=125;await context.poll();assert.equal(elements.learnmode.textContent,'ACTIVE');assert.equal(elements.learncorrection.textContent,'125.0 ns/second');
 timers.clear();data.clock_state='HOLDOVER';await context.poll();assert.match(elements.status.textContent,/HOLDOVER/);assert.equal(elements.learnmode.textContent,'Waiting for qualified GPS/PPS');assert.equal(elements.ucapture.textContent,'Unavailable for this source');assert.equal(elements.utotal.textContent,'105.3 µs');
 timers.clear();data.rtc_osf=true;await context.poll();assert.match(elements.rtc.textContent,/Oscillator stopped/);
 timers.clear();data.rtc_present=false;await context.poll();assert.equal(elements.rtc.textContent,'Not connected');
 timers.clear();fail=true;await context.poll();assert.match(elements.status.textContent,/historical/);assert.equal(timers.size,1);
 assert.equal(context.document.body.className,'stale');
 assert.equal([...timers.values()][0].t,4000);
 timers.clear();fail=false;data.utc=null;data.local_time=null;data.clock_state='UNSYNCED';data.clock_uncertainty_us=null;
 data.ethernet_link=false;data.fix=false;data.pps=false;data.ntp_clock_map_valid=false;await context.poll();
 assert.equal(elements.utc.textContent,'Unqualified');assert.equal(elements.error.textContent,'Unqualified');
 assert.equal(elements.stamps.textContent,'Software fallback');assert.equal(elements.eth.textContent,'Link down');assert.equal(timers.size,1);
 console.log('P4 dashboard: actual embedded JS, healthy/unsynced/offline states, timezone and one polling timer passed');
})().catch(e=>{console.error(e);process.exitCode=1});
'''.replace("IDS", json.dumps(ids)).replace("SCRIPT", json.dumps(script))
subprocess.run(["node", "-e", harness], check=True)
