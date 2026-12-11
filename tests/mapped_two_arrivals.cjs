// Node 22+ and Chromium; verify a running two-arrival recorded replay.
// Usage: node tests/mapped_two_arrivals.cjs [http://127.0.0.1:8108]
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



const root=process.argv[2]||'http://127.0.0.1:8108';
const journal=await(await fetch(root+'/operations/journal')).json();
const events=journal.attempts.flatMap(a=>a.outcome==='accepted'?a.record.events:[]);
const ids=['INBOUND_1','INBOUND_2'];
const state=async tick=>(await(await fetch(root+'/state?tick='+tick)).json()).snapshot;
const arrivals=Object.fromEntries(ids.map(id=>[id,{
  hold:events.find(e=>e.flight_id===id&&e.kind.kind==='phase_changed'&&e.kind.to==='holding').tick,
  land:events.find(e=>e.flight_id===id&&e.kind.kind==='clearance_accepted'&&e.kind.permission==='land').tick,
  approach:events.find(e=>e.flight_id===id&&e.kind.kind==='phase_changed'&&e.kind.to==='landing').tick,
  release:events.find(e=>e.flight_id===id&&e.kind.kind==='resource_released'&&e.kind.resource==='runway/10L').tick,
  parked:events.find(e=>e.flight_id===id&&e.kind.kind==='phase_changed'&&e.kind.to==='parked').tick,
}]));
const ordered=ids.toSorted((a,b)=>arrivals[a].land-arrivals[b].land);
assert.ok(arrivals[ordered[1]].land>=arrivals[ordered[0]].release);
const heldTick=Math.max(...ids.map(id=>arrivals[id].hold))+20;
const held=await state(heldTick),later=await state(heldTick+30);
for(const id of ids){
 const a=held.traffic.find(f=>f.flight_id===id),b=later.traffic.find(f=>f.flight_id===id);
 assert.equal(a.phase,'holding');assert.equal(a.pose.on_ground,false);
 assert.equal(a.origin_stand,null);assert.notEqual(a.pose.latitude,b.pose.latitude);
 assert.ok(arrivals[id].approach>=arrivals[id].land);
}
assert.equal(held.arrival_routes.length,6);
assert.equal(new Set(held.arrival_routes.map(r=>r.label)).size,6);
const duringFirst=await state(arrivals[ordered[0]].land);
assert.equal(duringFirst.traffic.find(f=>f.flight_id===ordered[1]).phase,'holding');
const finished=await state(10000);
assert.equal(finished.traffic.filter(f=>f.phase==='departed').length,6);
assert.equal(finished.traffic.filter(f=>f.phase==='parked').length,2);
assert.equal(finished.map_playback.complete,true);
assert.equal(finished.traffic.find(f=>f.flight_id==='INBOUND_1').destination_stand,'C12');
assert.equal(finished.traffic.find(f=>f.flight_id==='INBOUND_2').destination_stand,'C14');
await call('Runtime.enable');await call('Page.enable');
await call('Emulation.setDeviceMetricsOverride',{width:1440,height:1100,deviceScaleFactor:1,mobile:false});
await call('Page.navigate',{url:root+'/?capture=1'});
for(let i=0;i<150;i++){if(await ev("typeof window.shadowMapCapture==='function'"))break;await sleep(100);}
await ev(`window.shadowMapCapture(${heldTick})`);
await ev("document.getElementById('map-circuit').click();document.querySelector('.radar-panel').scrollIntoView();[...document.querySelectorAll('.aircraft-row')].find(r=>r.textContent.includes('INBOUND_2')).click()");
assert.match(await ev("document.getElementById('selected-aircraft').textContent"),/HOLDING/);
assert.match(await ev("document.getElementById('selected-aircraft').textContent"),/TO C14/);
fs.writeFileSync('/tmp/shadow-two-arrivals-holding.png',Buffer.from((await call('Page.captureScreenshot')).data,'base64'));
await ev(`window.shadowMapCapture(${finished.tick})`);
await ev("document.getElementById('map-circuit').click();document.getElementById('map-in').click();document.getElementById('map-in').click()");
fs.writeFileSync('/tmp/shadow-two-arrivals-parked.png',Buffer.from((await call('Page.captureScreenshot')).data,'base64'));
assert.equal(await ev("[...document.querySelectorAll('.aircraft-row')].filter(r=>r.textContent.includes('PARKED')).length"),2);
await call('Emulation.setDeviceMetricsOverride',{width:390,height:844,deviceScaleFactor:1,mobile:true});
await ev('window.scrollTo(0,0)');await sleep(200);
assert.equal(await ev('document.documentElement.scrollWidth<=window.innerWidth'),true);
await call('Page.navigate',{url:root+'/'});await sleep(1200);
const before=await ev("document.querySelector('#clock').textContent");await sleep(1200);
assert.notEqual(await ev("document.querySelector('#clock').textContent"),before);
assert.deepEqual(errors,[]);
console.log(JSON.stringify({arrivals,finished:finished.tick,checks:'two moving holds, exclusive arrival runway use, separate stands, six departures, route labels, selected flight, desktop/mobile and autoplay'}));
})().catch(e=>{console.error(e);process.exitCode=1;}).finally(()=>{ws?.close();browser?.kill();setTimeout(()=>fs.rmSync(temp,{recursive:true,force:true}),500);});
