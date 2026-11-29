"""Arrival taxi permissions and runway release through the full C12 round trip."""
import http.server
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import threading
import time
import urllib.request
from mock_session import free_port, wait_for

class Handler(http.server.BaseHTTPRequestHandler):
    approve=False
    valid=False
    block_next=False
    entered=threading.Event()
    release=threading.Event()
    def log_message(self,*_):pass
    def do_POST(self):
        req=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        ctx=json.loads(req['messages'][1]['content']);prompt=req['messages'][0]['content']
        if 'decision' in ctx:
            d=ctx['decision'];pilot=ctx['role']=='pilot_readback'
            arrival=d['action']=='taxi_in'
            if arrival: assert d['route_id']==ctx['flight_plan']['arrival_taxi']['id']
            if arrival and not pilot and type(self).block_next:
                type(self).block_next=False;self.entered.set();self.release.wait(15)
            answer={'decision_id':d['id'],'flight_id':d['flight_id'],'route_id':d['route_id'] if not arrival or not pilot or self.valid else 'wrong-landing-route',
                    'callsign':'CASCADE21','action':d['action'],'choice':('readback' if pilot else 'approve' if not arrival or self.approve else 'hold'),'reason':'landing fixture'}
        elif 'private cockpit conversation' in prompt:
            answer={'speak':True,'callsign':'CASCADE21','text':'Positive rate.'}
        elif 'fictional pilot' in prompt:
            answer={'speak':True,'callsign':'CASCADE21','text':'Planned circuit, cleared for takeoff, CASCADE21','acknowledged':True}
        elif ctx['traffic'][0]['takeoff_cleared']:
            answer={'speak':False,'callsign':'','text':'','takeoff_clearance':False}
        else:
            answer={'speak':True,'callsign':'CASCADE21','text':'CASCADE21, planned circuit, runway 10L, cleared for takeoff','takeoff_clearance':True}
        data=json.dumps({'choices':[{'message':{'content':json.dumps(answer)}}]}).encode()
        self.send_response(200);self.send_header('Content-Length',str(len(data)));self.end_headers();self.wfile.write(data)

root=Path(__file__).resolve().parents[1]
model=http.server.ThreadingHTTPServer(('127.0.0.1',0),Handler)
thread=threading.Thread(target=model.serve_forever,daemon=True);thread.start()
try:
    with tempfile.TemporaryDirectory() as tmp:
        port=free_port();base=f'http://127.0.0.1:{port}'
        env=os.environ.copy()
        for k in ('SHADOW_OPENAP_DATA_DIR','SHADOW_LLM_KEY','SHADOW_TOWER_CONTROLLER','SHADOW_DEPARTURE_RELEASE_TICK'):env.pop(k,None)
        env.update(SHADOW_TELEMETRY='departure',SHADOW_TAXI_DEMO='c12',SHADOW_CIRCUIT='1',SHADOW_LANDING='1',SHADOW_ARRIVAL_TAXI='1',SHADOW_GROUND_CONTROLLER='model',SHADOW_TOWER_CONTROLLER='scripted',
                   SHADOW_LISTEN=f'127.0.0.1:{port}',SHADOW_DATA_DIR=tmp,SHADOW_DEPARTURE_STEP_SECONDS='15',SHADOW_ASSESS_SECONDS='1',SHADOW_RADIO_INTERVAL_SECONDS='0',SHADOW_TTS_PROVIDER='none',
                   SHADOW_LLM_MODEL='mock',SHADOW_LLM_ENDPOINT=f'http://127.0.0.1:{model.server_port}/chat')
        child=subprocess.Popen([str(root/'target/debug/shadow-tower')],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        def get(path='/state'):
            with urllib.request.urlopen(base+path,timeout=3) as r:return json.load(r)
        def post(action):
            with urllib.request.urlopen(urllib.request.Request(base+'/control/'+action,data=b'',method='POST'),timeout=3):pass
        def phase(name):
            s=get()['snapshot'];return s if s['aircraft'] and s['aircraft'][0]['inferred_phase']==name else None
        def events(fid):return get(f'/flights/{fid}/events')
        def decisions(fid,status):return [e for e in events(fid) if e['kind']=='arrival_taxi_decision_'+status]
        def position(s):
            o=s['aircraft'][0]['observation'];return o['latitude'],o['longitude'],o['altitude_m']
        try:
            held=wait_for(lambda:phase('awaiting arrival taxi'),seconds=110);fid=held['flight_id'];plan=held['flight_plan']['arrival_taxi']
            wait_for(lambda:decisions(fid,'held'));time.sleep(1.2)
            assert get()['snapshot']['tick']==held['tick'] and position(get()['snapshot'])==position(held)
            assert held['runway_occupancy']=='10L OCCUPIED · SIMULATED'
            Handler.approve=True;wait_for(lambda:decisions(fid,'rejected'))
            assert phase('awaiting arrival taxi') and not decisions(fid,'accepted')
            db=sqlite3.connect(Path(tmp)/'flights.sqlite3')
            db.execute("CREATE TRIGGER reject_landing_accept BEFORE UPDATE ON movement_decisions WHEN NEW.status='accepted' BEGIN SELECT RAISE(ABORT,'fixture write failure'); END;");db.commit()
            Handler.valid=True
            stopped=wait_for(lambda:(s if not (s:=get()['snapshot'])['playing'] else None))
            assert position(stopped)==position(held) and not decisions(fid,'accepted')
            assert stopped['runway_occupancy']=='10L OCCUPIED · SIMULATED'
            db.execute('DROP TRIGGER reject_landing_accept');db.commit();db.close();post('start')
            wait_for(lambda:decisions(fid,'accepted'))
            exiting=wait_for(lambda:phase('exiting runway'))
            assert exiting['runway_occupancy']=='10L OCCUPIED · SIMULATED'
            taxiing=wait_for(lambda:phase('taxiing to stand'),seconds=20)
            assert taxiing['runway_occupancy']=='10L CLEAR · SIMULATED'
            post('pause');paused=get()['snapshot'];time.sleep(1.2);assert position(get()['snapshot'])==position(paused);post('start')
            done=wait_for(lambda:phase('parked'),seconds=60)
            assert not done['playing'] and done['aircraft'][0]['observation']['on_ground'] is True
            assert done['aircraft'][0]['observation']['velocity_ms']==0
            assert done['runway_occupancy']=='10L CLEAR · SIMULATED'
            assert position(done)[:2]==(plan['taxi']['waypoints'][-1]['latitude_deg'],plan['taxi']['waypoints'][-1]['longitude_deg'])
            progress=done['departure_progress'];assert progress==get(f'/flights/{fid}/progress')
            assert progress['return_entry_tick']<=progress['approach_started_tick']<progress['touchdown_tick']<progress['landing_complete_tick']
            assert progress['landing_complete_tick']<progress['runway_vacated_tick']<progress['parked_tick']
            accepted=decisions(fid,'accepted');assert len(accepted)==1;did=accepted[0]['details']['decision']['id']
            history=events(fid);stages=[e['kind'] for e in history if e['details'].get('decision',{}).get('id')==did]
            assert stages==['arrival_taxi_decision_requested','arrival_taxi_decision_issued','arrival_taxi_decision_read_back','arrival_taxi_decision_accepted']
            radio=[e for e in history if e['kind']=='radio_transmission' and e['details'].get('arrival_taxi_decision_id')==did]
            assert [e['details']['speaker'] for e in radio]==['pilot','controller','pilot']
            assert max(e['sequence'] for e in radio)<accepted[0]['sequence']
            post('save');saved=json.loads((Path(tmp)/'session.json').read_text())
            assert saved['frames'][-1]['departure_progress']==progress
            assert any(f['aircraft'] and f['aircraft'][0]['inferred_phase']=='touchdown' for f in saved['frames'])
            post('start');time.sleep(1.2);assert not get()['snapshot']['playing'] and position(get()['snapshot'])==position(done)
            post('replay');wait_for(lambda:get()['snapshot']['mode']=='replay')
            post('reset');assert get()['snapshot']['flight_id']!=fid
            assert get()['snapshot']['departure_progress']['parked_tick'] is None
            assert get(f'/flights/{fid}/progress')==progress
        finally:
            Handler.release.set();child.terminate();child.wait(timeout=5)
finally:
    model.shutdown();model.server_close();thread.join()
print('PASS: arrival taxi held clock, wrong readback, failed commit, runway exit, taxi to C12, pause, persisted milestones, replay and reset')
