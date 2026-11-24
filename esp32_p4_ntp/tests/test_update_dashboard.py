"""Run the actual update-page JS, including rejected uploads and lost links."""
import ast
import json
from pathlib import Path
import re
import subprocess

source = Path('esp32_p4_ntp/main/p4_ota.c').read_text()
literal = source.split('static const char *update_page=', 1)[1].split('\n\nvoid p4_ota_heartbeat', 1)[0]
page = ''.join(ast.literal_eval(x) for x in re.findall(r'"(?:[^"\\]|\\.)*"', literal))
script = page.split('<script>', 1)[1].split('</script>', 1)[0]
harness = r'''
const vm=require('node:vm'),assert=require('node:assert/strict');
const elements=Object.fromEntries(['info','form','image','key','send','result'].map(id=>[id,{textContent:'',value:'',disabled:true}]));
let submit,instances=[];
elements.form.addEventListener=(name,f)=>{assert.equal(name,'submit');submit=f};
const data={receiver:'UBX',version:'0.3.0',slot:'ota_0',max_image_bytes:1966080,enabled:true,busy:false,pending_verify:false};
class XHR {
 constructor(){this.upload={};this.headers={};instances.push(this)}
 open(method,path){assert.equal(method,'POST');assert.equal(path,'/api/update')}
 setRequestHeader(k,v){this.headers[k]=v}
 send(file){this.file=file}
}
const context={document:{getElementById:id=>elements[id]},XMLHttpRequest:XHR,
 fetch:async()=>({ok:true,json:async()=>data})};
vm.createContext(context);vm.runInContext(SCRIPT,context);
(async()=>{
 await new Promise(r=>setImmediate(r));
 assert.equal(elements.send.disabled,false);assert.match(elements.info.textContent,/UBX.*0.3.0.*ota_0/);
 elements.image.files=[{name:'pico_time_p4.bin',size:1000}];elements.key.value='a'.repeat(64);
 await submit({preventDefault(){}});let xhr=instances.at(-1);
 assert.equal(xhr.headers['X-Update-Key'],'a'.repeat(64));assert.equal(elements.key.value,'');assert.equal(elements.send.disabled,true);
 assert.equal(xhr.headers['Content-Type'],'application/octet-stream');assert.equal(xhr.file,elements.image.files[0]);
 xhr.upload.onprogress({lengthComputable:true,loaded:500,total:1000});assert.match(elements.result.textContent,/50%/);
 xhr.status=400;xhr.responseText='{"error":"Wrong receiver"}';xhr.onload();assert.equal(elements.result.textContent,'Wrong receiver');assert.equal(elements.send.disabled,false);
 await submit({preventDefault(){}});xhr=instances.at(-1);xhr.status=200;xhr.responseText='{"ok":true}';xhr.onload();
 assert.match(elements.result.textContent,/verified.*Restarting/);assert.equal(elements.send.disabled,true);
 xhr.onerror();assert.match(elements.result.textContent,/Check the dashboard/);assert.equal(elements.send.disabled,false);
 const count=instances.length;elements.image.files=[{size:1966081}];await submit({preventDefault(){}});assert.equal(instances.length,count);
 console.log('P4 update dashboard: actual JS, key header/clearing, progress, success, rejection, oversized files and connection loss passed');
})().catch(e=>{console.error(e);process.exitCode=1});
'''.replace('SCRIPT', json.dumps(script))
subprocess.run(['node', '-e', harness], check=True)
