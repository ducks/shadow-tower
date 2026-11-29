"""Ground decisions control movement and survive as a correlated SQLite audit trail."""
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
    approve_pushback=False
    approve_taxi=False
    valid_readback=False
    takeoff=False
    block_next=False
    entered=threading.Event()
    release=threading.Event()
    def log_message(self,*_):pass
    def do_POST(self):
        req=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        ctx=json.loads(req['messages'][1]['content']);prompt=req['messages'][0]['content']
        if 'decision' in ctx:
            d=ctx['decision'];pilot=ctx['role']=='pilot_readback'
            plan=ctx['flight_plan']
            assert plan['id']==d['flight_plan_id'] and plan['revision']==d['flight_plan_revision']
            assert plan['flight_id']==d['flight_id'] and plan['callsign']=='CASCADE21'
            assert plan['departure_stand']=='C12' and plan['ground_route_id']==d['route_id']
            assert plan['departure_airport']==plan['destination_airport']=='KPDX'
            assert d['requested_tick']>=plan['scheduled_release_tick']==5
            if not pilot and type(self).block_next:
                type(self).block_next=False;self.entered.set();self.release.wait(15)
            approve=self.approve_pushback if d['action']=='pushback' else self.approve_taxi
            answer={'decision_id':d['id'],'flight_id':d['flight_id'],'route_id':d['route_id'] if not pilot or self.valid_readback else 'wrong-route',
                    'callsign':'CASCADE21','action':d['action'],'choice':('readback' if pilot else 'approve' if approve else 'hold'),'reason':'fixture decision'}
        elif 'private cockpit conversation' in prompt:
            answer={'speak':True,'callsign':'CASCADE21','text':'Positive rate.'}
        elif 'fictional pilot' in prompt:
            answer={'speak':True,'callsign':'CASCADE21','text':'cleared for takeoff, CASCADE21','acknowledged':self.takeoff}
        elif ctx['traffic'][0]['takeoff_cleared']:
            answer={'speak':False,'callsign':'','text':'','takeoff_clearance':False}
        else:
            answer={'speak':True,'callsign':'CASCADE21','text':'CASCADE21, runway 10L, cleared for takeoff','takeoff_clearance':True}
        data=json.dumps({'choices':[{'message':{'content':json.dumps(answer)}}]}).encode()
        self.send_response(200);self.send_header('Content-Length',str(len(data)));self.end_headers();self.wfile.write(data)

root=Path(__file__).resolve().parents[1]
model=http.server.ThreadingHTTPServer(('127.0.0.1',0),Handler)
thread=threading.Thread(target=model.serve_forever,daemon=True);thread.start()
try:
    with tempfile.TemporaryDirectory() as tmp:
        port=free_port();base=f'http://127.0.0.1:{port}'
        env=os.environ.copy()
        for k in ('SHADOW_CIRCUIT','SHADOW_TOWER_CONTROLLER','SHADOW_LANDING','SHADOW_OPENAP_DATA_DIR','SHADOW_LLM_KEY','SHADOW_GROUND_CONTROLLER','SHADOW_DEPARTURE_RELEASE_TICK'):env.pop(k,None)
        env.update(SHADOW_TELEMETRY='departure',SHADOW_TAXI_DEMO='c12',SHADOW_LISTEN=f'127.0.0.1:{port}',SHADOW_DATA_DIR=tmp,
                   SHADOW_DEPARTURE_RELEASE_TICK='5',SHADOW_DEPARTURE_STEP_SECONDS='15',SHADOW_ASSESS_SECONDS='1',SHADOW_RADIO_INTERVAL_SECONDS='0',SHADOW_TTS_PROVIDER='none',
                   SHADOW_LLM_MODEL='mock',SHADOW_LLM_ENDPOINT=f'http://127.0.0.1:{model.server_port}/chat')
        child=subprocess.Popen([str(root/'target/debug/shadow-tower')],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        def get(path='/state'):
            with urllib.request.urlopen(base+path,timeout=3) as r:return json.load(r)
        def post(action):
            with urllib.request.urlopen(urllib.request.Request(base+'/control/'+action,data=b'',method='POST'),timeout=3):pass
        def phase(name):
            s=get()['snapshot'];return s if s['aircraft'] and s['aircraft'][0]['inferred_phase']==name else None
        def events(fid):return get(f'/flights/{fid}/events')
        def decisions(fid,status,action):
            return [e for e in events(fid) if e['kind']=='ground_decision_'+status and e['details']['decision']['action']==action]
        def position(s):
            o=s['aircraft'][0]['observation'];return o['latitude'],o['longitude']
        try:
            initial=wait_for(lambda:phase('awaiting pushback'));fid=initial['flight_id']
            plan=initial['flight_plan']
            assert plan['airborne_route']['source']['kind']=='fictional_simulation'
            assert len(plan['airborne_route']['waypoints'])==6
            assert all(p['id'].startswith('SIM-') for p in plan['airborne_route']['waypoints'])
            assert plan==next(f for f in get('/flights') if f['id']==fid)['flight_plan']
            assert plan==next(e for e in events(fid) if e['kind']=='flight_plan_created')['details']
            wait_for(lambda:decisions(fid,'held','pushback'));assert position(get()['snapshot'])==position(initial)
            Handler.approve_pushback=True
            wait_for(lambda:decisions(fid,'rejected','pushback'));assert phase('awaiting pushback')
            assert not decisions(fid,'accepted','pushback')
            Handler.valid_readback=True
            wait_for(lambda:decisions(fid,'accepted','pushback'))
            waiting=wait_for(lambda:phase('awaiting taxi'),seconds=20)
            wait_for(lambda:decisions(fid,'held','taxi'));assert position(waiting)==position(get()['snapshot'])
            Handler.valid_readback=False;Handler.approve_taxi=True
            wait_for(lambda:decisions(fid,'rejected','taxi'));assert phase('awaiting taxi')
            assert not decisions(fid,'accepted','taxi')
            # Force the acceptance transaction to fail after a correct readback.
            db=sqlite3.connect(Path(tmp)/'flights.sqlite3')
            db.execute("CREATE TRIGGER reject_ground_accept BEFORE UPDATE ON movement_decisions WHEN NEW.status='accepted' BEGIN SELECT RAISE(ABORT,'fixture write failure'); END;");db.commit()
            Handler.valid_readback=True
            stopped=wait_for(lambda:(s if not (s:=get()['snapshot'])['playing'] else None))
            assert position(stopped)==position(waiting)
            assert not decisions(fid,'accepted','taxi')
            db.execute('DROP TRIGGER reject_ground_accept');db.commit();db.close();post('start')
            wait_for(lambda:decisions(fid,'accepted','taxi'))
            wait_for(lambda:phase('holding short'),seconds=35)
            assert not get()['snapshot']['aircraft'][0]['takeoff_cleared']
            Handler.takeoff=True
            wait_for(lambda:phase('departure complete'),seconds=35)
            history=events(fid)
            progress=get()['snapshot']['departure_progress']
            assert progress==get(f'/flights/{fid}/progress')
            fields={'pushback_started_tick':'pushing back','taxi_started_tick':'taxiing','takeoff_roll_started_tick':'takeoff roll','initial_climb_tick':'initial climb','completed_tick':'departure complete'}
            for key,phase_name in fields.items():
                assert progress[key]==next(e['tick'] for e in history if e['kind']=='departure_phase' and e['details']['phase']==phase_name)
            assert progress['pushback_started_tick']>decisions(fid,'accepted','pushback')[0]['tick']
            for action in ('pushback','taxi'):
                accepted=decisions(fid,'accepted',action);assert len(accepted)==1
                did=accepted[0]['details']['decision']['id']
                stages=[e['kind'] for e in history if e['details'].get('decision',{}).get('id')==did]
                assert stages==['ground_decision_requested','ground_decision_issued','ground_decision_read_back','ground_decision_accepted'],stages
                radio=[e for e in history if e['kind']=='radio_transmission' and e['details'].get('ground_decision_id')==did]
                assert [e['details']['speaker'] for e in radio]==['pilot','controller','pilot']
                assert max(e['sequence'] for e in radio)<accepted[0]['sequence']
            post('save');saved=json.loads((Path(tmp)/'session.json').read_text());assert saved['airport']['taxi_trace']['pushback']
            assert any(f.get('flight_plan')==plan for f in saved['frames'])
            # An in-flight model response from a reset flight must not grant motion.
            Handler.block_next=True;Handler.approve_pushback=True;post('reset')
            old=get()['snapshot']['flight_id'];assert Handler.entered.wait(10)
            post('reset');new=get()['snapshot']['flight_id'];assert old!=new
            assert get()['snapshot']['flight_plan']['id']!=plan['id']
            assert get()['snapshot']['flight_plan']['flight_id']==new
            assert all(tick is None for tick in get()['snapshot']['departure_progress'].values())
            assert get(f'/flights/{fid}/progress')==progress
            Handler.approve_pushback=False;Handler.release.set()
            wait_for(lambda:decisions(old,'cancelled','pushback'))
            wait_for(lambda:decisions(new,'held','pushback'))
            assert not decisions(new,'accepted','pushback') and phase('awaiting pushback')
            db=sqlite3.connect(Path(tmp)/'flights.sqlite3')
            assert db.execute("SELECT COUNT(*) FROM movement_decisions WHERE flight_id=? AND status='accepted'",(fid,)).fetchone()[0]==2
            db.close()
        finally:
            Handler.release.set();child.terminate();child.wait(timeout=5)
finally:
    model.shutdown();model.server_close();thread.join()
print('PASS: ground holds, matched readbacks, durable decisions, write-failure stop, stale-reset rejection, and complete departure')
