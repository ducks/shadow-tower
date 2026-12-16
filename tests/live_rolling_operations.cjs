// Node 22+ and Chromium; verify a running live rolling-arrival server.
// Usage: node tests/live_rolling_operations.cjs [http://127.0.0.1:8112]
const assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const {spawn}=require('node:child_process');
const temp=fs.mkdtempSync(path.join(os.tmpdir(),'shadow-live-browser-'));let browser,ws;
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
(async()=>{
browser=spawn('chromium',['--headless','--no-sandbox','--disable-gpu','--remote-debugging-port=0',`--user-data-dir=${temp}`,'about:blank'],{stdio:['ignore','ignore','pipe']});
let browserErrors='';browser.stderr.on('data',chunk=>{browserErrors+=chunk;});
let port;for(let i=0;i<100;i++){try{port=fs.readFileSync(temp+'/DevToolsActivePort','utf8').split('\n')[0];break;}catch{}await sleep(100);}
assert.ok(port, 'Chromium did not start: '+browserErrors);
const pages=await(await fetch(`http://127.0.0.1:${port}/json`)).json();ws=new WebSocket(pages[0].webSocketDebuggerUrl);await new Promise(r=>ws.addEventListener('open',r,{once:true}));
let seq=0;const pending=new Map(),errors=[];ws.onmessage=({data})=>{const m=JSON.parse(data);if(m.id){const p=pending.get(m.id);pending.delete(m.id);m.error?p.reject(m.error):p.resolve(m.result);}else if(m.method==='Runtime.exceptionThrown')errors.push(m.params);};
const call=(method,params={})=>new Promise((resolve,reject)=>{const id=++seq;pending.set(id,{resolve,reject});ws.send(JSON.stringify({id,method,params}));});
const ev=async expression=>{const r=await call('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true});if(r.exceptionDetails)throw Error(JSON.stringify(r.exceptionDetails));return r.result.value;};



const root=process.argv[2]||'http://127.0.0.1:8112';
const snapshot=(await(await fetch(root+'/state')).json()).snapshot;
assert.ok(snapshot.map_live);
assert.equal(snapshot.segmented_surface,true);
assert.equal(snapshot.traffic.length,8);
assert.equal(snapshot.map_playback,undefined);
await call('Runtime.enable');await call('Page.enable');
await call('Emulation.setDeviceMetricsOverride',{width:1440,height:1100,deviceScaleFactor:1,mobile:false});
await call('Page.navigate',{url:root+'/'});
for(let i=0;i<150;i++){if((await ev("document.querySelector('.intro p').textContent")).includes('8 flights'))break;await sleep(100);}
assert.match(await ev("document.querySelector('.intro p').textContent"),/8 flights/);
assert.match(await ev("document.body.textContent"),/LIVE CONTROLLER/);
await ev("document.querySelector('.radar-panel').scrollIntoView();document.querySelector('.aircraft-row')?.click()");
fs.writeFileSync('/tmp/shadow-live-rolling.png',Buffer.from((await call('Page.captureScreenshot')).data,'base64'));
await call('Emulation.setDeviceMetricsOverride',{width:390,height:844,deviceScaleFactor:1,mobile:true});
await ev('window.scrollTo(0,0)');await sleep(200);
assert.equal(await ev('document.documentElement.scrollWidth<=window.innerWidth'),true);
assert.deepEqual(errors,[]);
console.log(JSON.stringify({tick:snapshot.tick,phase:snapshot.map_live.phase,checks:'eight-flight live page, segmented surface, selected flight, desktop/mobile and no browser exceptions'}));
})().catch(e=>{console.error(e);process.exitCode=1;}).finally(()=>{ws?.close();browser?.kill();setTimeout(()=>fs.rmSync(temp,{recursive:true,force:true}),500);});
