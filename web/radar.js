(() => {
  const canvas = document.querySelector('#radar'), ctx = canvas.getContext('2d');
  const traffic = document.querySelector('#traffic'), messages = document.querySelector('#transmissions');
  let airport, viewRadius = 50, current = [], selected = null, lastMode = '', lastGeneration = null, unlocked = false, audio = new Audio(), queue = [], playing = false, simPlaying = true, activeId = null, trafficFilter = 'all', scheduleFilter = 'arrival', currentSchedule = {flights:[],status:'Schedule not configured'}, channel='tower', lastSnapshot=null;
  const seen = new Set(), positions = new Map();
  let camera, showCircuit=false;
  const text = (selector, value) => { document.querySelector(selector).textContent = value; };
  function project(lat, lon, width, height) { return camera.project(lat,lon,width,height); }
  function drawContext(w,h) {
    if(viewRadius>8)return;
    ctx.save();
    const features=airport.context?.features || [], labels=[], named=new Set();
    const order={apron:0,taxiway:1,taxilane:1,parking_position:2,building:3,hangar:3,terminal:4,jet_bridge:5,gate:6,holding_position:7};
    for(const f of [...features].sort((a,b)=>(order[a.properties.kind]??0)-(order[b.properties.kind]??0))){
      const g=f.geometry,k=f.properties.kind;
      const polygon=g.type==='Polygon'||g.type==='MultiPolygon';
      const paths=g.type==='Polygon'?g.coordinates:g.type==='MultiPolygon'?g.coordinates.flat():g.type==='LineString'?[g.coordinates]:[];
      const points=paths.flat().map(([lon,lat])=>project(lat,lon,w,h));
      if(points.length && (points.every(p=>p[0]<0)||points.every(p=>p[0]>w)||points.every(p=>p[1]<0)||points.every(p=>p[1]>h)))continue;
      ctx.beginPath();
      for(const path of paths){path.forEach(([lon,lat],i)=>{const p=project(lat,lon,w,h);i?ctx.lineTo(...p):ctx.moveTo(...p);});if(polygon)ctx.closePath();}
      if(polygon){ctx.fillStyle=k==='apron'?'#24312f':k==='terminal'?'#607578':'#3e5054';ctx.fill('evenodd');ctx.strokeStyle=k==='apron'?'#41504a':'#91a4a3';ctx.lineWidth=1;ctx.stroke();}
      else if(paths.length){ctx.strokeStyle=k==='jet_bridge'?'#b2c3be':k==='parking_position'?'#556c63':'#657f65';ctx.lineWidth=k==='jet_bridge'?3:1;ctx.stroke();}
      else if(g.type==='Point' && (k==='gate'||k==='holding_position') && viewRadius<1.5){const p=project(g.coordinates[1],g.coordinates[0],w,h);ctx.fillStyle=k==='gate'?'#d9d7ae':'#b39662';ctx.fillRect(p[0]-2,p[1]-2,4,4);}
      const name=f.properties.name||f.properties.ref;
      const show=name && ((k==='terminal'&&viewRadius<4)||((k==='building'||k==='hangar')&&viewRadius<.8)||(k==='taxiway'&&viewRadius<2)||(k==='gate'&&viewRadius<.7));
      if(show && !named.has(name)){
        const p=g.type==='Point'?project(g.coordinates[1],g.coordinates[0],w,h):points.reduce((a,b)=>[a[0]+b[0]/points.length,a[1]+b[1]/points.length],[0,0]);
        if(p[0]>20&&p[0]<w-20&&p[1]>30&&p[1]<h-35){labels.push({name,p,k});named.add(name);}
      }
    }
    ctx.font='10px monospace';ctx.textAlign='center';
    const placed=[];
    for(const {name,p,k} of labels){const width=ctx.measureText(name).width+8,box=[p[0]-width/2,p[1]-12,width,15];if(placed.some(b=>box[0]<b[0]+b[2]&&box[0]+box[2]>b[0]&&box[1]<b[1]+b[3]&&box[1]+box[3]>b[1]))continue;placed.push(box);ctx.fillStyle='#101e19dd';ctx.fillRect(...box);ctx.fillStyle=k==='terminal'?'#dae5df':'#9fb6a2';ctx.fillText(name,p[0],p[1]);}
    ctx.restore();
  }
  function drawTaxiTrace(w,h) {
    if(viewRadius>8)return;
    ctx.save();
    ctx.lineWidth=2;ctx.setLineDash([4,3]);
    for(const f of airport.taxi_trace?.display?.features || []){
      if(f.geometry?.type!=='LineString')continue;
      ctx.strokeStyle=f.properties.stage==='pushback'?'#bca5ed':f.properties.stage==='approach'?'#7bd8cf':'#dfb56c';
      ctx.beginPath();f.geometry.coordinates.forEach(([lon,lat],i)=>{const p=project(lat,lon,w,h);i?ctx.lineTo(...p):ctx.moveTo(...p);});ctx.stroke();
    }
    const stand=airport.taxi_trace?.pushback?.waypoints?.[0];
    if(stand){const p=project(stand.latitude_deg,stand.longitude_deg,w,h);ctx.fillStyle='#c9b9ed';ctx.font='11px monospace';ctx.fillText(`${lastSnapshot?.flight_plan?.departure_stand || 'STAND'} · START`,p[0]+10,p[1]+15);}
    const hold=airport.taxi_trace?.approach?.waypoints?.at(-1);
    if(hold){const p=project(hold.latitude_deg,hold.longitude_deg,w,h);ctx.setLineDash([]);ctx.strokeStyle='#eaf8ed';ctx.beginPath();ctx.arc(...p,4,0,Math.PI*2);ctx.stroke();if(viewRadius<1){ctx.fillStyle='#cde7d3';ctx.font='11px monospace';ctx.fillText(`${lastSnapshot?.flight_plan?.radio?.hold_point || 'HOLD'} · HOLD SHORT`,p[0]+10,p[1]+15);}}
    ctx.restore();
  }
  function drawCircuit(w,h) {
    const departures=[...(lastSnapshot?.departure_routes || []), ...(lastSnapshot?.arrival_routes || [])];
    if(showCircuit && departures.length){
      ctx.save();ctx.strokeStyle='#8edbc9';ctx.fillStyle='#b9eadb';ctx.lineWidth=2;ctx.setLineDash([7,5]);ctx.font='11px monospace';
      const drawn=new Set();
      for(const route of departures){
        const key=JSON.stringify(route.points);if(drawn.has(key))continue;drawn.add(key);
        ctx.beginPath();route.points.forEach((p,i)=>{const xy=project(p.latitude_deg,p.longitude_deg,w,h);i?ctx.lineTo(...xy):ctx.moveTo(...xy);});ctx.stroke();
        const last=route.label_at_start?route.points[0]:route.points.at(-1),xy=project(last.latitude_deg,last.longitude_deg,w,h);ctx.fillRect(xy[0]-3,xy[1]-3,6,6);ctx.fillText(route.label || `${route.handoff_nm} NM HANDOFF`,xy[0]+9,xy[1]-9);
      }
      ctx.restore();return;
    }
    const route=lastSnapshot?.flight_plan?.airborne_route;if(!showCircuit || !route)return;
    ctx.save();ctx.strokeStyle='#a9b9ff';ctx.fillStyle='#c1ceff';ctx.lineWidth=2;ctx.setLineDash([7,5]);ctx.beginPath();
    const points=route.waypoints,markers=points.map(p=>({...p}));ctx.moveTo(...project(points[0].latitude_deg,points[0].longitude_deg,w,h));
    const distance=(a,b)=>Math.hypot((b.latitude_deg-a.latitude_deg)*111195.08,(b.longitude_deg-a.longitude_deg)*111195.08*Math.cos((a.latitude_deg+b.latitude_deg)/2*Math.PI/180));
    const toward=(a,b,t)=>({latitude_deg:a.latitude_deg+(b.latitude_deg-a.latitude_deg)*t,longitude_deg:a.longitude_deg+(b.longitude_deg-a.longitude_deg)*t});
    for(let i=1;i<points.length-1;i++){const [a,b,c]=points.slice(i-1,i+2);if(route.turn_trim_m){const incoming=distance(a,b),outgoing=distance(b,c),trim=Math.min(route.turn_trim_m,incoming*.45,outgoing*.45),entry=toward(b,a,trim/incoming),exit=toward(b,c,trim/outgoing);markers[i]={...b,latitude_deg:(entry.latitude_deg+2*b.latitude_deg+exit.latitude_deg)/4,longitude_deg:(entry.longitude_deg+2*b.longitude_deg+exit.longitude_deg)/4};ctx.lineTo(...project(entry.latitude_deg,entry.longitude_deg,w,h));ctx.quadraticCurveTo(...project(b.latitude_deg,b.longitude_deg,w,h),...project(exit.latitude_deg,exit.longitude_deg,w,h));}else ctx.lineTo(...project(b.latitude_deg,b.longitude_deg,w,h));}
    ctx.lineTo(...project(points.at(-1).latitude_deg,points.at(-1).longitude_deg,w,h));ctx.stroke();
    const landing=lastSnapshot.flight_plan.landing_plan;if(landing){ctx.strokeStyle='#efc68e';ctx.beginPath();[landing.entry,landing.touchdown,landing.stop].forEach((p,i)=>{const xy=project(p.latitude_deg,p.longitude_deg,w,h);i?ctx.lineTo(...xy):ctx.moveTo(...xy);});ctx.stroke();}
    const arrival=lastSnapshot.flight_plan.arrival_taxi;
    if(arrival){for(const [route,color] of [[arrival.exit,'#efc68e'],[arrival.taxi,'#8edbc9']]){ctx.strokeStyle=color;ctx.beginPath();route.waypoints.forEach((p,i)=>{const xy=project(p.latitude_deg,p.longitude_deg,w,h);i?ctx.lineTo(...xy):ctx.moveTo(...xy);});ctx.stroke();}}
    ctx.setLineDash([]);ctx.font='10px monospace';
    // Display fly-by markers at curve midpoints; retain source control points in the plan.
    markers.forEach(p=>{const xy=project(p.latitude_deg,p.longitude_deg,w,h);ctx.beginPath();ctx.arc(...xy,3,0,Math.PI*2);ctx.fill();ctx.fillText(p.id,xy[0]+7,xy[1]-7);});ctx.restore();
  }
  function resize() { const r=canvas.getBoundingClientRect(), d=devicePixelRatio||1; canvas.width=Math.round(r.width*d); canvas.height=Math.round(r.height*d); ctx.setTransform(d,0,0,d,0,0); }
  function pavementFeatures() {
    return (airport?.pavement?.features || []).filter(f => {
      const g=f.geometry, p=f.properties;
      if(p?.airport !== airport.icao || !g)return false;
      const polygon=g.type==='Polygon' && p.kind==='runway_pavement_proposal';
      if(!polygon && !(g.type==='LineString' && p.kind==='displaced_threshold'))return false;
      const paths=polygon?g.coordinates:[g.coordinates];
      return Array.isArray(paths) && paths.length>0 && paths.every(path=>Array.isArray(path) && path.length>=(polygon?4:2) && path.every(c=>Array.isArray(c) && c.length===2 && c.every(Number.isFinite) && Math.abs(c[0])<=180 && Math.abs(c[1])<=90));
    });
  }
  function drawPavement(w,h) {
    const features=pavementFeatures();
    if(!features.some(f=>f.geometry.type==='Polygon'))return false;
    ctx.save();
    for(const f of features){
      const polygon=f.geometry.type==='Polygon';
      const paths=polygon?f.geometry.coordinates:[f.geometry.coordinates];
      ctx.beginPath();
      for(const path of paths){path.forEach(([lon,lat],i)=>{const point=project(lat,lon,w,h);i?ctx.lineTo(...point):ctx.moveTo(...point);});if(polygon)ctx.closePath();}
      ctx.lineWidth=polygon?1:2;
      ctx.strokeStyle=polygon?'#d7aa72':'#f5e49b';
      if(polygon){ctx.fillStyle='#766043';ctx.fill('evenodd');}
      ctx.stroke();
      if(polygon){const [lon,lat]=paths[0][0],point=project(lat,lon,w,h);ctx.fillStyle='#e5c59b';ctx.font='10px monospace';ctx.fillText(f.properties.runway,point[0]+5,point[1]-7);}
    }
    ctx.restore();return true;
  }
  function draw() {
    requestAnimationFrame(draw); if (!airport) return;
    const {width:w,height:h}=canvas.getBoundingClientRect(); ctx.clearRect(0,0,w,h);
    drawContext(w,h);
    const pixelsPerKm=Math.min(w,h)*.43/viewRadius;
    const target=130/pixelsPerKm, power=10**Math.floor(Math.log10(target));
    const distance=[1,2,5,10].map(v=>v*power).filter(v=>v<=target).at(-1)||power;
    const length=distance*pixelsPerKm;
    ctx.strokeStyle='#91aa96';ctx.lineWidth=2;ctx.beginPath();ctx.moveTo(24,h-48);ctx.lineTo(24+length,h-48);ctx.stroke();
    ctx.fillStyle='#91aa96';ctx.font='10px monospace';ctx.fillText(distance<1?`${Math.round(distance*1000)} m`:`${Number(distance.toPrecision(3))} km`,24,h-58);
    ctx.fillText('N ↑',w-50,48);
    if(viewRadius>8 || !drawPavement(w,h))airport.runways.forEach(r=>{let a=project(r.a_lat,r.a_lon,w,h),b=project(r.b_lat,r.b_lon,w,h);ctx.strokeStyle='#d7aa72';ctx.lineWidth=3;ctx.beginPath();ctx.moveTo(...a);ctx.lineTo(...b);ctx.stroke();ctx.lineWidth=1;});
    if(lastSnapshot?.segmented_surface && viewRadius < 3) {
      ctx.save();
      for(const cell of lastSnapshot.surface_cells || []) {
        const [south,west,north,east]=cell.bounds;
        const a=project(north,west,w,h),b=project(south,east,w,h);
        ctx.fillStyle=selected===cell.owner?'rgba(227,187,135,.22)':'rgba(110,202,221,.16)';
        ctx.fillRect(a[0],a[1],b[0]-a[0],b[1]-a[1]);
      }
      ctx.restore();
    }
    drawTaxiTrace(w,h);
    drawCircuit(w,h);
    const aircraftLabels=[];
    current.forEach(a=>{const o=a.observation, target=project(o.latitude,o.longitude,w,h), old=positions.get(o.icao24)||target; const p=(lastSnapshot?.map_playback||lastSnapshot?.map_live)?target:[old[0]+(target[0]-old[0])*.035,old[1]+(target[1]-old[1])*.035];positions.set(o.icao24,p);
      ctx.strokeStyle='#355a3b';ctx.beginPath();a.trail.forEach(([lat,lon],i)=>{const q=project(lat,lon,w,h);i?ctx.lineTo(...q):ctx.moveTo(...q)});ctx.lineTo(...p);ctx.stroke();
      ctx.save();ctx.translate(...p);ctx.rotate((o.heading_deg ?? 0)*Math.PI/180);ctx.fillStyle=selected===o.icao24?'#e3bb87':'#b5ffb0';ctx.beginPath();if(o.heading_deg==null){ctx.arc(0,0,3,0,Math.PI*2)}else{ctx.moveTo(0,-7);ctx.lineTo(5,5);ctx.lineTo(0,3);ctx.lineTo(-5,5);ctx.closePath()}ctx.fill();ctx.restore();
      ctx.font='10px monospace';const labelWidth=Math.max(65,ctx.measureText(o.callsign).width)+8;
      let labelY=p[1]-3;const labelX=p[0]+10;
      for(let i=0;i<current.length;i++){
        if(!aircraftLabels.some(b=>labelX<b.x+b.w&&labelX+labelWidth>b.x&&labelY-11<b.y+28&&labelY+15>b.y))break;
        labelY+=30;
      }
      aircraftLabels.push({x:labelX,y:labelY-11,w:labelWidth});
      if(labelY!==p[1]-3){ctx.strokeStyle='#779c79';ctx.beginPath();ctx.moveTo(...p);ctx.lineTo(labelX,labelY);ctx.stroke();}
      ctx.fillStyle='#101e19dd';ctx.fillRect(labelX-2,labelY-11,labelWidth,28);
      ctx.fillStyle='#c0edb9';ctx.fillText(o.callsign,labelX,labelY);ctx.fillStyle='#779c79';ctx.fillText(o.altitude_m == null ? 'ALT —' : `${Math.round(o.altitude_m*3.28084)} FT`,labelX,labelY+13);
    });
  }
  function updateCamera() {
    viewRadius=camera.radius; positions.clear();
    text('#scope-range',viewRadius<1?`${Math.round(viewRadius*1000)} M RANGE`:`${Number(viewRadius.toPrecision(3))} KM RANGE`);
  }
  function fitAirport() {
    if(!camera)return;
    camera.fit(airport.runways.flatMap(r=>[[r.a_lat,r.a_lon],[r.b_lat,r.b_lon]]));updateCamera();
  }
  function dimensions() { return canvas.getBoundingClientRect(); }
  function zoomCenter(factor) { if(!camera)return;const r=dimensions();camera.zoom(factor,r.width/2,r.height/2,r.width,r.height);updateCamera(); }
  function circuitVisibility(visible){showCircuit=visible;document.querySelector('#map-circuit').setAttribute('aria-pressed',String(visible));document.querySelector('#circuit-note').hidden=!visible;}
  document.querySelector('#map-fit').addEventListener('click',()=>{circuitVisibility(false);fitAirport();});
  document.querySelector('#map-circuit').addEventListener('click',()=>{const route=lastSnapshot?.flight_plan?.airborne_route,departures=[...(lastSnapshot?.departure_routes || []), ...(lastSnapshot?.arrival_routes || [])];if((!route && !departures.length) || !camera)return;circuitVisibility(!showCircuit);if(showCircuit){const points=departures.length?departures.flatMap(r=>r.points):route.waypoints;camera.fit(points.map(p=>[p.latitude_deg,p.longitude_deg]).concat(airport.runways.flatMap(r=>[[r.a_lat,r.a_lon],[r.b_lat,r.b_lon]])));updateCamera();}else fitAirport();});
  document.querySelector('#map-in').addEventListener('click',()=>zoomCenter(0.7));
  document.querySelector('#map-out').addEventListener('click',()=>zoomCenter(1/0.7));
  canvas.addEventListener('wheel',e=>{
    if(!camera)return;e.preventDefault();const r=dimensions();
    const delta=e.deltaY*(e.deltaMode===1?16:e.deltaMode===2?r.height:1);
    camera.zoom(Math.exp(Math.max(-1,Math.min(1,delta*0.002))),e.clientX-r.left,e.clientY-r.top,r.width,r.height);updateCamera();
  },{passive:false});
  const pointers=new Map();
  function gesture() {
    const p=[...pointers.values()].slice(0,2);
    return p.length===1?{x:p[0].x,y:p[0].y,d:0}:{x:(p[0].x+p[1].x)/2,y:(p[0].y+p[1].y)/2,d:Math.hypot(p[0].x-p[1].x,p[0].y-p[1].y)};
  }
  canvas.addEventListener('pointerdown',e=>{
    if(!camera || e.button!==0)return;
    canvas.focus({preventScroll:true});canvas.setPointerCapture(e.pointerId);
    pointers.set(e.pointerId,{x:e.clientX,y:e.clientY});canvas.classList.add('dragging');
  });
  canvas.addEventListener('pointermove',e=>{
    if(!pointers.has(e.pointerId))return;
    const before=gesture();pointers.set(e.pointerId,{x:e.clientX,y:e.clientY});const after=gesture(),r=dimensions();
    if(before.d>0 && after.d>0)camera.zoom(before.d/after.d,before.x-r.left,before.y-r.top,r.width,r.height);
    camera.pan(after.x-before.x,after.y-before.y,r.width,r.height);updateCamera();
  });
  function releasePointer(e){pointers.delete(e.pointerId);if(!pointers.size)canvas.classList.remove('dragging');}
  for(const event of ['pointerup','pointercancel','lostpointercapture'])canvas.addEventListener(event,releasePointer);
  canvas.addEventListener('keydown',e=>{
    if(!camera)return;const r=dimensions();
    const shifts={ArrowLeft:[60,0],ArrowRight:[-60,0],ArrowUp:[0,60],ArrowDown:[0,-60]};
    if(shifts[e.key]){e.preventDefault();camera.pan(...shifts[e.key],r.width,r.height);updateCamera();}
    else if(['+','=','-','Home'].includes(e.key)){e.preventDefault();if(e.key==='Home')fitAirport();else zoomCenter(e.key==='-'?1/0.7:0.7);}
  });
  function setAirport(value) {
    airport=value;
    document.querySelector('#context-note').hidden=!airport.context;
    const available=pavementFeatures().some(f=>f.geometry.type==='Polygon');
    const sources=[...new Set(pavementFeatures().map(f=>f.properties.source?.name).filter(Boolean))].join(', ') || 'source recorded with geometry';
    text('#surface-note',available?`Runway pavement approximations · ${sources}${airport.taxi_trace?.pushback?' · proposed pushback and taxi':airport.taxi_trace?' · configured taxi route':''}`:'Runway centerlines · pavement geometry unavailable in this session');
  }
  const audioToggle=document.querySelector('#audio-toggle'); audioToggle.setAttribute('aria-pressed','false');
  function playNext() { if(!unlocked || !simPlaying || playing || !queue.length)return; const item=queue.shift(); playing=true; activeId=item.id; document.querySelectorAll('.message').forEach(n=>n.classList.toggle('active',n.dataset.id===item.id)); audio.src=item.url; audio.play().catch(()=>{playing=false; unlocked=false;audioToggle.setAttribute('aria-pressed','false');audioToggle.textContent='◖ ENABLE AUDIO';text('#radio-status','Audio needs another click');}); }
  audio.onended=audio.onerror=()=>{playing=false;activeId=null;document.querySelectorAll('.message').forEach(n=>n.classList.remove('active'));playNext();};
  audioToggle.addEventListener('click',()=>{unlocked=!unlocked;audioToggle.setAttribute('aria-pressed',String(unlocked));audioToggle.textContent=unlocked?'◖ MUTE AUDIO':'◖ ENABLE AUDIO';if(unlocked){playNext();}else{audio.pause();queue=[];playing=false;activeId=null;document.querySelectorAll('.message').forEach(n=>n.classList.remove('active'));}});
  function showDetail(a){const tracked=lastSnapshot?.traffic?.find(f=>f.flight_id===a.flight_id);const el=document.querySelector('#selected-aircraft');el.replaceChildren();const label=document.createElement('span'), name=document.createElement('strong'), metrics=document.createElement('div');label.className='label';label.textContent='AIRCRAFT DETAIL / INFERRED';name.textContent=a.observation.callsign;metrics.className='metrics';[a.observation.altitude_m == null ? 'ALT —' : `${Math.round(a.observation.altitude_m*3.28084)} FT`,a.observation.heading_deg == null ? 'HEADING —' : `${Math.round(a.observation.heading_deg)}° TRUE`,a.observation.velocity_ms == null ? 'SPEED —' : `${Math.round(a.observation.velocity_ms*1.94384)} KT`,a.inferred_phase.toUpperCase(),...(tracked?.origin_stand ? [`FROM ${tracked.origin_stand}`] : []),...(tracked?.arrival_profile ? [`TO ${tracked.destination_stand}`] : []),...(tracked?.bank_deg != null ? [`BANK ${Math.abs(tracked.bank_deg).toFixed(0)}°${tracked.bank_deg<0?' L':tracked.bank_deg>0?' R':''}`] : []),...(lastSnapshot?.flight_id===a.flight_id && lastSnapshot?.trajectory?.kind==='openap' ? [`${lastSnapshot.trajectory.requested_aircraft.toUpperCase()} / OPENAP`] : lastSnapshot?.flight_id===a.flight_id && lastSnapshot?.trajectory?.kind==='scripted' ? ['SCRIPTED TRAJECTORY'] : []),...(a.assigned_heading_deg != null ? [`ASSIGNED ${a.assigned_heading_deg}° TRUE`] : []),...(a.assigned_altitude_ft != null ? [`ASSIGNED ${a.assigned_altitude_ft} FT`] : [])].forEach(v=>{const s=document.createElement('span');s.textContent=v;metrics.append(s)});el.append(label,name,metrics);const plan=lastSnapshot?.flight_plan;if(plan && plan.flight_id===a.flight_id){const summary=document.createElement('p');summary.className='hint micro';summary.textContent=`FLIGHT PLAN: ${plan.departure_airport} → ${plan.destination_airport} · ${plan.intent}. ${plan.departure_stand ? `Stand ${plan.departure_stand} · ` : ''}Planned runway ${plan.planned_departure_runway}. Scheduled release T + ${plan.scheduled_release_tick} ticks (${plan.seconds_per_tick}s/tick). ${plan.execution_scope} Plan is intent; movement requires clearance.`;el.append(summary);if(plan.airborne_route){const route=document.createElement('p');route.className='hint micro';route.textContent='FICTIONAL ROUTE PROPOSAL: '+plan.airborne_route.waypoints.map(p=>`${p.id} (${Math.round(p.altitude_m_msl*3.28084)} ft MSL)`).join(' → ');el.append(route);}}if(a.schedule_match){const match=document.createElement('p');match.className='hint micro';match.textContent=`${a.observation.source==='simulation'?'SIMULATED FLIGHT PLAN':'POSSIBLE SCHEDULE MATCH (CALLSIGN ONLY)'}: ${a.schedule_match.number} / ${a.schedule_match.direction} / ${a.schedule_match.other_airport||'airport unknown'}`;el.append(match);}}
  function renderTraffic(){ traffic.replaceChildren(); const visible=current.filter(a=>trafficFilter==='all' || (trafficFilter==='arrival' && (['approach','possible arrival','awaiting landing clearance','final approach','touchdown','landing roll','landing complete','awaiting arrival taxi','exiting runway','taxiing to stand','parked'].includes(a.inferred_phase))) || (trafficFilter==='departure' && !['awaiting landing clearance','final approach','touchdown','landing roll','landing complete','awaiting arrival taxi','exiting runway','taxiing to stand','parked'].includes(a.inferred_phase) && (a.inferred_phase==='departure' || a.inferred_phase==='possible departure' || a.schedule_match?.direction==='departure'))); if(!visible.length){const empty=document.createElement('div');empty.className='traffic-empty';empty.textContent=trafficFilter==='all'?'No observations available.':'No flights currently inferred in this category.';traffic.append(empty);} visible.forEach(a=>{const row=document.createElement('div');row.className='aircraft-row';const altitude=a.observation.altitude_m==null?'—':`${Math.round(a.observation.altitude_m*3.28084)}′`;[a.observation.callsign+(a.observation.source==='opensky' && Date.now()/1000-a.observation.observed_at>60?' · STALE':''),a.inferred_phase.toUpperCase(),altitude].forEach(v=>{const s=document.createElement('span');s.textContent=v;row.append(s)});row.onclick=()=>{selected=a.observation.icao24;showDetail(a);if(lastSnapshot)renderMessages(lastSnapshot,false)};traffic.append(row)});}
  document.querySelectorAll('[data-traffic]').forEach(button=>button.addEventListener('click',()=>{trafficFilter=button.dataset.traffic;document.querySelectorAll('[data-traffic]').forEach(b=>{const selected=b===button;b.classList.toggle('active',selected);b.setAttribute('aria-pressed',String(selected));});renderTraffic();}));
  function renderDepartureProgress(){
    const panel=document.querySelector('#departure-progress'),plan=lastSnapshot?.flight_plan,progress=lastSnapshot?.departure_progress;
    panel.replaceChildren();panel.hidden=!plan || !progress || scheduleFilter!=='departure';if(panel.hidden)return;
    const label=document.createElement('span');label.className='label';label.textContent=`${plan.callsign} / SCHEDULE & ACTUAL MOVEMENT`;panel.append(label);
    const time=tick=>{const seconds=tick*plan.seconds_per_tick;return `T + ${String(Math.floor(seconds/3600)).padStart(2,'0')}:${String(Math.floor(seconds/60)%60).padStart(2,'0')}:${String(seconds%60).padStart(2,'0')}`;};
    const grid=document.createElement('dl');grid.className='milestone-grid';
    const rows=[['Scheduled release',plan.scheduled_release_tick],['Pushback started',progress.pushback_started_tick],['Taxi started',progress.taxi_started_tick],['Takeoff roll',progress.takeoff_roll_started_tick],['Initial climb',progress.initial_climb_tick],['Departure complete',progress.completed_tick]];
    if(plan.circuit_enabled)rows.push(['Circuit started',progress.circuit_started_tick],['Return entry',progress.return_entry_tick]);
    if(plan.landing_plan)rows.push(['Approach started',progress.approach_started_tick],['Touchdown',progress.touchdown_tick],['Rollout complete',progress.landing_complete_tick]);
    if(plan.arrival_taxi)rows.push(['Runway vacated',progress.runway_vacated_tick],[`Parked at ${plan.arrival_taxi.stand}`,progress.parked_tick]);
    rows.forEach(([name,tick])=>{const item=document.createElement('div'),term=document.createElement('dt'),value=document.createElement('dd');term.textContent=name;value.textContent=tick==null?'Not observed':time(tick);item.append(term,value);grid.append(item);});panel.append(grid);
    const note=document.createElement('p');note.className='hint micro';note.textContent='Simulated elapsed time · movement times are recorded when each phase begins. Scheduled release makes the flight eligible; it still needs clearance.';panel.append(note);
  }
  function renderSchedule(){renderDepartureProgress();const board=document.querySelector('#schedule-board');board.replaceChildren();text('#schedule-status',currentSchedule.status || 'Schedule not configured');const flights=(currentSchedule.flights||[]).filter(f=>f.direction===scheduleFilter);if(!flights.length){const empty=document.createElement('p');empty.className='hint';empty.textContent=currentSchedule.updated_at?'No flights returned in this category.':'Connect a schedule provider to see a separate flight board.';board.append(empty);}flights.forEach(f=>{const item=document.createElement('div'),name=document.createElement('strong'),detail=document.createElement('span');item.className='schedule-flight';name.textContent=f.number;detail.textContent=`${f.other_airport||'—'} · ${f.scheduled_local||'time unknown'} · ${f.status||'status unknown'}`;item.append(name,detail);board.append(item)});}
  document.querySelectorAll('[data-schedule]').forEach(button=>button.addEventListener('click',()=>{scheduleFilter=button.dataset.schedule;document.querySelectorAll('[data-schedule]').forEach(b=>{const selected=b===button;b.classList.toggle('active',selected);b.setAttribute('aria-pressed',String(selected));});renderSchedule();}));
  function renderMessages(snapshot, queueNew) {
    const all=[...(snapshot.transmissions||[]).map(m=>({...m,channel:'tower'})),...(snapshot.cockpit_transmissions||[]).map(m=>({...m,channel:'cockpit'}))];
    const chosen=current.find(a=>a.observation.icao24===selected)||current[0];
    messages.replaceChildren();
    const visible=all.filter(m=>m.channel===channel && (channel!=='cockpit'||m.flight_id===chosen?.flight_id));
    if(!visible.length){const empty=document.createElement('div');empty.className='empty';empty.textContent=channel==='cockpit'?'No cockpit conversation for this flight yet.':'The frequency is quiet.';messages.append(empty);}
    visible.forEach(m=>{const row=document.createElement('div'),name=document.createElement('strong'),body=document.createElement('p');row.className=`message ${m.speaker||'pilot'}${m.id===activeId?' active':''}`;row.dataset.id=m.id;name.textContent=channel==='cockpit'?`COCKPIT / ${m.callsign}`:`${m.speaker.toUpperCase()} / ${m.callsign}`;body.textContent=m.text;row.append(name,body);if(m.audio_url){const play=document.createElement('button');play.type='button';play.className='message-play';play.textContent='▶ PLAY';play.setAttribute('aria-label',`Play ${channel} transmission`);play.onclick=()=>{audio.pause();queue=[];playing=true;activeId=m.id;unlocked=true;audioToggle.setAttribute('aria-pressed','true');audioToggle.textContent='◖ MUTE AUDIO';document.querySelectorAll('.message').forEach(n=>n.classList.toggle('active',n.dataset.id===m.id));audio.src=m.audio_url;audio.play().catch(()=>{playing=false;activeId=null;text('#radio-status','Audio needs another click');});};row.append(play);}messages.append(row);});
    if(queueNew)all.forEach(m=>{if(!seen.has(m.id)){seen.add(m.id);if(m.audio_url && unlocked && m.channel===channel && (channel!=='cockpit'||m.flight_id===chosen?.flight_id))queue.push({id:m.id,url:m.audio_url});}});
    playNext();
  }
  document.querySelectorAll('[data-channel]').forEach(button=>button.addEventListener('click',()=>{channel=button.dataset.channel;document.querySelectorAll('[data-channel]').forEach(b=>{const active=b===button;b.classList.toggle('active',active);b.setAttribute('aria-pressed',String(active));});audio.pause();queue=[];playing=false;activeId=null;if(lastSnapshot)renderMessages(lastSnapshot,false);}));
  function update(snapshot) {
    if(lastSnapshot?.flight_plan?.id!==snapshot.flight_plan?.id)circuitVisibility(false);
    const departures=[...(snapshot.departure_routes || []), ...(snapshot.arrival_routes || [])];
    document.querySelector('#map-circuit').hidden=!snapshot.flight_plan?.airborne_route && !departures.length;
    document.querySelector('#map-circuit').textContent=snapshot.arrival_routes?.length?'Flight routes':departures.length?'Departure routes':'Circuit';
    text('#circuit-note',snapshot.arrival_routes?.length?'Published departures · synthetic inbound, circular hold and final approach. Airborne separation is not modeled.':departures.length?'Published departure path · dashed line ends at the local handoff boundary. Speed and climb use a simulation profile.':snapshot.flight_plan?.arrival_taxi?'Fictional round trip · separate landing and arrival-taxi clearances.':snapshot.flight_plan?.landing_plan?'Fictional circuit and landing · approach requires a separate clearance.':snapshot.flight_plan?.circuit_enabled?'Fictional simulated circuit · pauses at return entry before approach.':'Fictional circuit proposal · dashed route is planned, not yet flown.');
    if(lastMode!==snapshot.mode && snapshot.mode==='departure'){scheduleFilter='departure';document.querySelectorAll('[data-schedule]').forEach(b=>{const isSelected=b.dataset.schedule===scheduleFilter;b.classList.toggle('active',isSelected);b.setAttribute('aria-pressed',String(isSelected));});}
    if((lastMode && lastMode!==snapshot.mode) || (lastGeneration!==null && lastGeneration!==snapshot.generation)){seen.clear();queue=[];audio.pause();playing=false;activeId=null;positions.clear();} lastMode=snapshot.mode;lastGeneration=snapshot.generation;
    const openapButton=document.querySelector('[data-scenario="openap"]');if(openapButton){openapButton.disabled=!snapshot.openap_available;openapButton.title=snapshot.openap_available?'Start an OpenAP-backed departure':'Set SHADOW_OPENAP_DATA_DIR and restart the server to enable';}
    const selectedScenario=snapshot.mode==='departure'?(snapshot.flight_plan?.landing_plan?'Simulated departure, circuit and landing: separate clearances release movement along an illustrative path.':snapshot.trajectory?.kind==='openap'?'openap':'scripted'):'original';document.querySelectorAll('[data-scenario]').forEach(b=>b.setAttribute('aria-pressed',String(b.dataset.scenario===selectedScenario)));
    if(document.querySelector('#scenario-hint'))text('#scenario-hint',snapshot.openap_available?'Starting a scenario creates a fresh flight.':'OpenAP departure requires SHADOW_OPENAP_DATA_DIR; restart after configuring it.');
    const program=snapshot.broadcast_program, banner=document.querySelector('#broadcast-status');
    if(banner){
      banner.hidden=!program && !snapshot.map_playback && !snapshot.map_live;
      if(snapshot.map_live){const live=snapshot.map_live;banner.textContent=`LIVE CONTROLLER · ${live.model} · ${live.phase.replaceAll('_',' ')} · ${live.calls}/${live.max_calls} decisions · Shared simulation; clock pauses for controller replies. Airborne waits pause in place.`;}
      if(snapshot.map_playback){const config=snapshot.map_playback;banner.textContent=`${config.label} · ${config.step*1000/config.frame_ms}× playback · ${departures.length?'Configured flight paths; departures hand off at the local boundary.':'Illustrative C12/C14 routes; airborne waits pause in place.'} ${config.complete?`${config.flight_count || 2} flights complete.`:'Schedule incomplete.'}`;}
      if(snapshot.taxi_deadlock && (snapshot.map_live || snapshot.map_playback)){
        const waits=snapshot.taxi_deadlock.waits.map(w=>w.flight_id+' waits for '+w.owner+' at '+w.section);
        banner.textContent+=' · Taxi deadlock · '+waits.join(' · ');
      }
      if(program){
        const when=t=>new Date(t*1000).toLocaleString();
        const label=program.phase==='live'?'LIVE AI FLIGHT':program.phase==='replay'?`REPLAY · recorded ${when(program.recorded_at)}`:'WAITING FOR A FRESH AI FLIGHT';
        banner.textContent=`${snapshot.playing?'':'PAUSED · '}${label} · Next scheduled run: ${when(program.next_live_at)}${program.last_error?' · '+program.last_error:''}`;
      }
    }
    const sectionNote=document.querySelector('#section-note');
    if(sectionNote){sectionNote.hidden=!snapshot.segmented_surface;sectionNote.textContent='Section tracking active · Shaded cells show held ground footprints. Reservations can extend ahead; cells are conservative simulation areas.';}
    simPlaying=snapshot.playing; if(!simPlaying && playing) audio.pause(); else if(simPlaying && unlocked && playing && audio.paused) audio.play().catch(()=>{});
    lastSnapshot=snapshot;
    currentSchedule=snapshot.schedule || {flights:[],status:'Schedule not configured'};renderSchedule();
    const displaySeconds=snapshot.tick*(snapshot.flight_plan?.seconds_per_tick||1);
    current=snapshot.aircraft;const chosen=current.find(a=>a.observation.icao24===selected)||current[0];const history=document.querySelector('#flight-history');history.hidden=!(['simulation','departure'].includes(snapshot.mode) && chosen?.flight_id);if(!history.hidden)history.href='/flights/'+encodeURIComponent(chosen.flight_id)+'/events';
     text('#mode',snapshot.mode==='operations_map'?`${snapshot.map_playback?.flight_count || snapshot.aircraft.length} FLIGHTS`:snapshot.mode==='replay_ai'?'RECORDED + AI':snapshot.mode.toUpperCase());text('#track-count',String(current.length).padStart(2,'0'));text('#clock',`T + ${String(Math.floor(displaySeconds/60)).padStart(2,'0')}:${String(displaySeconds%60).padStart(2,'0')}`);text('#radio-status',snapshot.status);
    lastSnapshot=snapshot;renderTraffic();
    if(document.querySelector('#runway-occupancy'))text('#runway-occupancy',snapshot.runway_occupancy||'OCCUPANCY NOT OBSERVED');
    const source=snapshot.map_live?'Live multi-flight controller decisions on illustrative airport routes. Configured ground reservations are enforced; airborne separation is not modeled.':snapshot.mode==='operations_map'?(departures.length?'Published departure path with a simulation speed and climb profile. Ground sections are tracked; airborne separation is not modeled.':'Recorded multi-flight schedule on illustrative airport routes. Shared ground surface; no physical separation model.'):snapshot.mode.startsWith('replay')?'Recorded positions and inferred phases; simulated radio has no effect on aircraft.':snapshot.mode==='live'?'Live OpenSky observations may be stale; phases are inferred. Schedule matches are tentative.':snapshot.mode==='simulation'?'Simulated flight: heading and altitude instructions affect movement.':snapshot.mode==='departure'?(snapshot.flight_plan?.landing_plan?'Simulated departure, circuit and landing: separate clearances release movement along an illustrative path.':snapshot.trajectory?.kind==='openap'?`Simulated ${snapshot.trajectory.requested_aircraft.toUpperCase()} departure: OpenAP climb, projected along the runway heading.`:'Simulated departure: takeoff follows an AI clearance and pilot readback; the path is scripted.'):'Synthetic positions; phases are simulated.';
    text('#traffic-note',source);
    if(selected){const a=current.find(x=>x.observation.icao24===selected);if(a)showDetail(a);}
    lastSnapshot=snapshot;renderMessages(snapshot,true);
  }
  const pageUrl=new URL(window.location.href);
  if(pageUrl.searchParams.has('tick')){pageUrl.searchParams.delete('tick');history.replaceState(null,'',pageUrl.pathname+pageUrl.search+pageUrl.hash);}
  fetch('/state').then(r=>r.json()).then(x=>{
    setAirport(x.airport);camera=new MapCamera(airport.latitude,airport.longitude);
    if(['departure','operations_map'].includes(x.snapshot.mode))fitAirport();else updateCamera();
    update(x.snapshot);resize();draw();
    if(x.snapshot.map_playback) {
      const config=x.snapshot.map_playback;let tick=x.snapshot.tick,paused=false,busy=false;
      text('#connection','RECORDED SCHEDULE');
      document.querySelector('.intro p').textContent=`${config.flight_count || x.snapshot.aircraft.length} aircraft share an airport. Watch their clearances release movement along configured ground and airborne routes.`;
      document.querySelector('.sidebar h2').textContent='Clearance decisions';
      document.querySelector('.sidebar .hint').textContent='Recorded engine decisions; no generated radio or audio.';
      document.querySelector('#audio-toggle').hidden=true;
      // Explicit capture mode lets the review script seek exact recorded frames.
      if(new URLSearchParams(location.search).has('capture')) {
        paused=true;
        window.shadowMapCapture=async tick=>{
          const response=await fetch(`/state?tick=${tick}`);
          if(!response.ok)throw new Error('Capture frame unavailable');
          const frame=await response.json();positions.clear();update(frame.snapshot);
          await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
          return frame.snapshot.tick;
        };
      }
      const departures=[...(x.snapshot.departure_routes || []), ...(x.snapshot.arrival_routes || [])];
      const help=document.querySelector('#map-help');
      const play=document.createElement('button');play.type='button';play.textContent='PAUSE';
      play.onclick=()=>{paused=!paused;play.textContent=paused?'PLAY':'PAUSE';};
      const restart=document.createElement('button');restart.type='button';restart.textContent='RESTART';
      restart.onclick=()=>{if(busy)return;tick=config.start_tick;paused=false;play.textContent='PAUSE';positions.clear();};
      const playback=document.createElement('span');playback.className='scope-actions';playback.append(play,restart);if(departures.length)playback.append(document.querySelector('#map-circuit'));help.append(playback);
      const note=document.querySelector('#broadcast-status');note.hidden=false;
      note.textContent=`${config.label} · ${config.step*1000/config.frame_ms}× playback · ${departures.length?'Configured flight paths; departures hand off at the local boundary.':'Illustrative C12/C14 routes; airborne waits pause in place.'} ${config.complete?`${config.flight_count || 2} flights complete.`:'Schedule incomplete.'}`;
      setInterval(async()=>{
        if(paused||busy)return;
        busy=true;
        try {
          const response=await fetch(`/state?tick=${tick}`);if(!response.ok)throw new Error('Map playback unavailable');
          const next=await response.json();update(next.snapshot);
          if(tick>=config.end_tick){paused=true;play.textContent='PLAY';}
          else tick=Math.min(config.end_tick,tick+config.step);
        } catch(error){paused=true;play.textContent='PLAY';text('#connection',error.message);}
        finally{busy=false;}
      },config.frame_ms);
    } else if(x.snapshot.map_live) {
      text('#connection','LIVE CONTROLLER');
      document.querySelector('.intro p').textContent=`${x.snapshot.traffic.length} flights share an airport. The controller is making decisions as this run unfolds.`;
      document.querySelector('.sidebar h2').textContent='Clearance decisions';
      document.querySelector('.sidebar .hint').textContent='Live controller decisions validated by the simulation. No generated audio.';
      document.querySelector('#audio-toggle').hidden=true;
      let busy=false;
      setInterval(async()=>{
        if(busy)return;busy=true;
        try{const r=await fetch('/state');if(!r.ok)throw new Error('Live map unavailable');const next=await r.json();update(next.snapshot);text('#connection','LIVE CONTROLLER');}
        catch(error){text('#connection',error.message);}finally{busy=false;}
      },250);
    } else {
      const events=new EventSource('/events');events.onopen=()=>text('#connection','CONNECTED');events.onerror=()=>text('#connection','RECONNECTING');events.onmessage=e=>{try{update(JSON.parse(e.data));}catch(err){console.error(err);}};
    }
  }).catch(error=>text('#connection',error.message));
  window.addEventListener('resize',()=>{resize();positions.clear();});
  document.body.addEventListener('htmx:afterRequest',e=>{if(e.detail.successful)fetch('/state').then(r=>r.json()).then(x=>{setAirport(x.airport);update(x.snapshot);}).catch(console.error);});
  document.body.addEventListener('htmx:responseError',e=>{text('#radio-status',e.detail.xhr.responseText||'Session action failed');});
})();
