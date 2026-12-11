// Node 22+ and Chromium; verify a running mapped taxi-following replay.
// Usage: node tests/mapped_taxi_following.cjs [http://127.0.0.1:8109]
const assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const {spawn}=require('node:child_process');
const temp=fs.mkdtempSync(path.join(os.tmpdir(),'shadow-live-browser-'));let browser,ws;
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
(async()=>{
browser=spawn('chromium',['--headless','--no-sandbox','--disable-gpu','--remote-debugging-port=0',`--user-data-dir=${temp}`,'about:blank'],{stdio:'ignore'});
let port;for(let i=0;i<100;i++){try{port=fs.readFileSync(temp+'/DevToolsActivePort','utf8').split('\n')[0];break;}catch{}await sleep(100);}
const pages=await(await fetch(`http://127.0.0.1:${port}/json`)).json();ws=new WebSocket(pages[0].webSocketDebuggerUrl);await new Promise(r=>ws.addEventListener('open',r,{once:true}));
let seq=0;const pending=new Map(),errors=[];ws.onmessage=({data})=>{const m=JSON.parse(data);if(m.id){const p=pending.get(m.id);pending.delete(m.id);m.error?p.reject(m.error):p.resolve(m.result);}else if(m.method==='Runtime.exceptionThrown')errors.push(m.params);};
const call=(method,params={})=>new Promise((resolve,reject)=>{const id=++seq;pending.set(id,{resolve,reject});ws.send(JSON.stringify({id,method,params}));});
const ev=async expression=>{const r=await call('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true});if(r.exceptionDetails)throw Error(JSON.stringify(r.exceptionDetails));return r.result.value;};



const root=process.argv[2]||'http://127.0.0.1:8109';
const journal=await(await fetch(root+'/operations/journal')).json();
const state=async tick=>(await(await fetch(root+'/state?tick='+tick)).json()).snapshot;
const heldTick=300;
const held=await state(heldTick),later=await state(heldTick+1),finished=await state(10000);
const queued=held.traffic.filter(f=>f.phase==='taxiing_out'&&f.taxi_motion.speed_mps===0);
assert.ok(queued.length>=2);
assert.ok(held.traffic.filter(f=>f.phase==='taxiing_out').length>=3);
for(const f of queued){
 const after=later.traffic.find(a=>a.flight_id===f.flight_id);
 assert.equal(f.moving,false);
 if(after.taxi_motion?.speed_mps===0){assert.equal(after.pose.latitude,f.pose.latitude);assert.equal(after.pose.longitude,f.pose.longitude);}
}
assert.equal(finished.traffic.filter(f=>f.phase==='departed').length,6);
assert.equal(finished.map_playback.complete,true);
assert.equal(finished.tick,889);
assert.equal(journal.scenario.surface.following.gap_m,15);
await call('Runtime.enable');await call('Page.enable');
await call('Emulation.setDeviceMetricsOverride',{width:1440,height:1100,deviceScaleFactor:1,mobile:false});
await call('Page.navigate',{url:root+'/?capture=1'});
for(let i=0;i<150;i++){if(await ev("typeof window.shadowMapCapture==='function'"))break;await sleep(100);}
await ev(`window.shadowMapCapture(${heldTick})`);
await ev("document.querySelector('.radar-panel').scrollIntoView();[...document.querySelectorAll('.aircraft-row')].find(r=>r.textContent.includes('FLIGHT_C10')).click()");
assert.match(await ev("document.getElementById('selected-aircraft').textContent"),/TAXIING OUT/);
fs.writeFileSync('/tmp/shadow-taxi-following-queue.png',Buffer.from((await call('Page.captureScreenshot')).data,'base64'));
await ev(`window.shadowMapCapture(${finished.tick})`);
assert.equal(await ev("document.querySelectorAll('.aircraft-row').length"),0);
await call('Emulation.setDeviceMetricsOverride',{width:390,height:844,deviceScaleFactor:1,mobile:true});
await ev('window.scrollTo(0,0)');await sleep(200);
assert.equal(await ev('document.documentElement.scrollWidth<=window.innerWidth'),true);
await call('Page.navigate',{url:root+'/'});await sleep(1200);
const before=await ev("document.querySelector('#clock').textContent");await sleep(1200);
assert.notEqual(await ev("document.querySelector('#clock').textContent"),before);
assert.deepEqual(errors,[]);
console.log(JSON.stringify({queued:queued.map(f=>f.flight_id),finished:finished.tick,checks:'actual stopped queue poses, six departures, selected flight, desktop/mobile and autoplay'}));
})().catch(e=>{console.error(e);process.exitCode=1;}).finally(()=>{ws?.close();browser?.kill();setTimeout(()=>fs.rmSync(temp,{recursive:true,force:true}),500);});
