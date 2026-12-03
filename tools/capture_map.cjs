// Node 22+, Chromium and ffmpeg. Captures recorded playback; no model calls.
const fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const {spawn,spawnSync}=require('node:child_process');
const args=process.argv.slice(2), options={};
for(let i=0;i<args.length;i+=2)options[args[i]]=args[i+1];
const url=options['--url']||'http://127.0.0.1:8098';
const output=path.resolve(options['--output']||'data/map-review.gif');
const fps=Number(options['--fps']||4), step=Number(options['--step']||1);
if(!(fps>=1&&fps<=20&&Number.isInteger(step)&&step>=1))throw Error('Invalid fps/step');
if(fs.existsSync(output))throw Error('Output already exists');
const temporary=fs.mkdtempSync(path.join(os.tmpdir(),'shadow-capture-'));
let browser,ws;
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
(async()=>{
 const initial=await(await fetch(url+'/state')).json();
 const start=Number(options['--start']||initial.snapshot.map_playback.start_tick);
 // Default review is the first pushback, plus a few seconds of forward taxi.
 const journal=await(await fetch(url+'/operations/journal')).json();
 const first=journal.attempts.find(a=>a.outcome==='accepted'&&a.record.action.kind==='clear'&&a.record.action.permission==='pushback');
 const plan=journal.scenario.flights.find(f=>f.id===first.record.action.flight_id);
 const end=Number(options['--end']||Math.min(initial.snapshot.map_playback.end_tick,start+plan.durations.pushback+15));
 if(!(Number.isInteger(start)&&start>=0&&Number.isInteger(end)&&end>start&&end<=initial.snapshot.map_playback.end_tick&&(end-start)/step<=2000))throw Error('Invalid range or more than 2000 frames');
 browser=spawn(process.env.CHROMIUM||'chromium',['--headless','--no-sandbox','--disable-gpu','--remote-debugging-port=0',`--user-data-dir=${temporary}/browser`,'about:blank'],{stdio:'ignore'});
 let port;
 for(let i=0;i<100;i++){try{port=fs.readFileSync(temporary+'/browser/DevToolsActivePort','utf8').split('\n')[0];break;}catch{}await sleep(100);}
 if(!port)throw Error('Chromium did not start');
 const pages=await(await fetch(`http://127.0.0.1:${port}/json`)).json();ws=new WebSocket(pages[0].webSocketDebuggerUrl);await new Promise(r=>ws.addEventListener('open',r,{once:true}));
 let id=0;const pending=new Map(),errors=[];
 ws.onmessage=({data})=>{const m=JSON.parse(data);if(m.id){const p=pending.get(m.id);pending.delete(m.id);m.error?p.reject(m.error):p.resolve(m.result);}else if(m.method==='Runtime.exceptionThrown')errors.push(m.params);};
 const call=(method,params={})=>new Promise((resolve,reject)=>{const n=++id;pending.set(n,{resolve,reject});ws.send(JSON.stringify({id:n,method,params}));});
 const evaluate=async expression=>{const r=await call('Runtime.evaluate',{expression,awaitPromise:true,returnByValue:true});if(r.exceptionDetails)throw Error(JSON.stringify(r.exceptionDetails));return r.result.value;};
 await call('Runtime.enable');await call('Page.enable');await call('Emulation.setDeviceMetricsOverride',{width:1200,height:1000,deviceScaleFactor:1,mobile:false});
 await call('Page.navigate',{url:url+'/?capture=1'});
 for(let i=0;i<100;i++){if(await evaluate("typeof window.shadowMapCapture==='function'"))break;await sleep(100);}
 await evaluate("document.querySelector('.radar-panel').scrollIntoView();document.querySelector('#map-in').click();document.querySelector('#map-in').click()");
 const clip=await evaluate("(()=>{const r=document.querySelector('.workspace').getBoundingClientRect();return {x:r.x+scrollX,y:r.y+scrollY,width:r.width,height:Math.min(r.height,850),scale:1}})()");
 let count=0;
 for(let tick=start;tick<=end;tick=Math.min(tick+step,end)){
  await evaluate(`window.shadowMapCapture(${tick})`);
  const shot=await call('Page.captureScreenshot',{format:'png',clip,captureBeyondViewport:true});
  fs.writeFileSync(path.join(temporary,`frame-${String(count++).padStart(5,'0')}.png`),Buffer.from(shot.data,'base64'));
  if(tick===end)break;
 }
 if(errors.length)throw Error('Browser exceptions: '+JSON.stringify(errors));
 fs.mkdirSync(path.dirname(output),{recursive:true});
 const encoded=spawnSync('ffmpeg',['-hide_banner','-loglevel','error','-n','-framerate',String(fps),'-i',temporary+'/frame-%05d.png','-filter_complex','[0:v]split[a][b];[a]palettegen[p];[b][p]paletteuse=dither=bayer','-loop','0',output],{encoding:'utf8'});
 if(encoded.status!==0)throw Error(encoded.stderr);
 fs.writeFileSync(output+'.json',JSON.stringify({url,start,end,step,fps,frames:count,playback_speed:fps*step,journal},null,2));
 console.log(`${output}: ${count} frames, ticks ${start}–${end}, ${fps*step}× playback`);
})().catch(e=>{console.error(e);process.exitCode=1;}).finally(()=>{ws?.close();browser?.kill();setTimeout(()=>fs.rmSync(temporary,{recursive:true,force:true}),500);});
