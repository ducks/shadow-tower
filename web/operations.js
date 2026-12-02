/* The browser inspects immutable evidence; it never grants a clearance. */
(() => {
  const label = value => value.replaceAll('_', ' ');
  function checkpointAt(data, tick) {
    return data.checkpoints.reduce((found, c) => c.tick <= tick ? c : found, data.checkpoints[0]);
  }
  function holdsAt(data, checkpoint) {
    const holds = {};
    for (const a of data.journal.attempts.slice(0, checkpoint.attempts_end)) {
      if (a.outcome === 'held') holds[a.action.flight_id] = a.reason;
      else if (a.record.action.kind === 'clear') delete holds[a.record.action.flight_id];
    }
    return holds;
  }
  function segments(data, id) {
    const result = [];
    for (const c of data.checkpoints) {
      const phase = c.state.flights[id].phase;
      if (result.at(-1)?.phase !== phase) result.push({tick:c.tick, phase});
    }
    return result.map((s,i) => ({...s, end:result[i+1]?.tick ?? data.end_tick + 1}));
  }
  if (typeof module !== 'undefined') module.exports = {checkpointAt, holdsAt, segments};
  if (typeof document === 'undefined') return;
  const $ = id => document.getElementById(id);
  let data, tick = 0, timer;
  function element(tag, text, className) {
    const node = document.createElement(tag);
    if (text !== undefined) node.textContent = text;
    if (className) node.className = className;
    return node;
  }
  function stop() { clearInterval(timer); timer = undefined; $('play').textContent = 'Play'; }
  function seek(value) { tick = Math.max(0, Math.min(data.end_tick, value)); render(); }
  function play() {
    stop();
    if (tick === data.end_tick) seek(0);
    if (data.end_tick === 0) return;
    $('play').textContent = 'Pause';
    timer = setInterval(() => {seek(tick + 1); if (tick === data.end_tick) stop();}, Number($('speed').value));
  }
  function render() {
    const checkpoint = checkpointAt(data, tick), state = checkpoint.state;
    const holds = holdsAt(data, checkpoint);
    $('tick').value = tick; $('clock').textContent = `${tick} / ${data.end_tick}`;
    $('back').disabled = tick === 0; $('next').disabled = tick === data.end_tick;
    $('status').textContent = tick === data.end_tick
      ? (data.complete ? 'Run complete · all flights parked · replay verified' : 'Run incomplete · inspect the remaining phases and held clearances')
      : `Inspecting tick ${tick} · ${Object.keys(holds).length} held clearance${Object.keys(holds).length === 1 ? '' : 's'}`;
    $('resources').replaceChildren(...Object.entries(state.resources).map(([name,owner]) => {
      const card=element('div',undefined,`resource${owner ? ' busy' : ''}`);
      card.append(element('small',name.replace('/', ' · ')),element('strong',owner || 'Available')); return card;
    }));
    // Preserve timeline buttons/focus while playback updates their indicators.
    for (const [id,f] of Object.entries(state.flights)) {
      const card = document.querySelector(`[data-flight="${id}"]`);
      card.querySelector('.phase').textContent = label(f.phase);
      const reason = holds[id];
      card.querySelector('.wait-detail').textContent = reason
        ? `Held: ${reason.resource} belongs to ${reason.owner}.`
        : f.phase === 'at_stand' && tick < f.plan.release_tick
          ? `Scheduled release at tick ${f.plan.release_tick}.`
          : f.due_tick !== null ? `Stage completes at tick ${f.due_tick}.` : f.phase === 'parked' ? 'Parked; destination stand remains occupied.' : 'Waiting for the next permission.';
      card.querySelector('.wait-detail').classList.toggle('held',Boolean(reason));
      card.querySelector('.cursor').style.left = `${100*tick/(data.end_tick+1)}%`;
    }
    const rows=[];
    for (const a of data.journal.attempts.slice(0,checkpoint.attempts_end)) {
      const action=a.outcome==='held'?a.action:a.record.action;
      if(action.kind!=='clear'||($('filter').value && $('filter').value!==action.flight_id)) continue;
      const at=a.outcome==='held'?a.tick:a.record.tick;
      const row=element('li'), body=element('div');
      row.append(element('time',`T ${at}`),body);
      body.append(element('span',`${action.flight_id} · ${label(action.permission)} · ${a.outcome==='held'?'held':'accepted'}`,a.outcome==='held'?'held':''));
      const accepted=a.outcome==='accepted'?a.record.events.find(e=>e.kind.kind==='clearance_accepted'):null;
      body.append(element('small',a.outcome==='held'?`${a.reason.resource} is owned by ${a.reason.owner}`:`Waited ${accepted.kind.wait_ticks} ticks`));
      rows.unshift(row);
    }
    $('decisions').replaceChildren(...(rows.length?rows:[element('li','No clearance decisions at this tick.')]));
  }
  async function start() {
    const response=await fetch('/operations/data');
    if(!response.ok) throw new Error(`Experiment request failed (${response.status})`);
    data=await response.json();
    $('tick').max=data.end_tick;
    for(const plan of data.journal.scenario.flights) {
      const option=element('option',plan.id);option.value=plan.id;$('filter').append(option);
      const card=element('article',undefined,'flight');card.dataset.flight=plan.id;
      const heading=element('div',undefined,'flight-head');heading.append(element('h3',plan.id),element('span','', 'phase'));
      card.append(heading,element('p',`Stand ${plan.origin_stand} → ${data.journal.scenario.runway} → stand ${plan.destination_stand}`),element('p','','wait-detail'));
      const track=element('div',undefined,'track');track.setAttribute('aria-label',`${plan.id} phase timeline`);
      for(const s of segments(data,plan.id)) {
        const button=element('button',undefined,'segment');
        const name=`${plan.id}: ${label(s.phase)}, tick ${s.tick}`;button.title=name;button.setAttribute('aria-label',name);
        if(['circuit','taking_off','landing'].includes(s.phase))button.classList.add('air');
        if(['at_stand','holding_short','awaiting_landing','awaiting_taxi','awaiting_taxi_in'].includes(s.phase))button.classList.add('wait');
        if(s.phase==='parked')button.classList.add('parked');
        button.style.width=`${100*(s.end-s.tick)/(data.end_tick+1)}%`;
        button.addEventListener('click',()=>{stop();seek(s.tick);});track.append(button);
      }
      track.append(element('span',undefined,'cursor'));
      const axis=element('div',undefined,'track-labels');axis.append(element('span','T 0'),element('span',`T ${data.end_tick}`));
      card.append(track,axis);$('flights').append(card);
    }
    for(const id of ['play','back','next','restart','tick'])$(id).disabled=false;
    $('play').addEventListener('click',()=>timer?stop():play());
    $('back').addEventListener('click',()=>{stop();seek(tick-1);});
    $('next').addEventListener('click',()=>{stop();seek(tick+1);});
    $('restart').addEventListener('click',()=>{stop();seek(0);});
    $('tick').addEventListener('input',()=>{stop();seek(Number($('tick').value));});
    $('speed').addEventListener('change',()=>{if(timer)play();});
    $('filter').addEventListener('change',render);
    render();
  }
  start().catch(error=>{$('status').textContent=`Could not load experiment: ${error.message}`;});
})();
