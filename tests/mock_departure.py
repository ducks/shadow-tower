"""Test AI clearance, acknowledgement, and the complete fictional departure."""
import http.server
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import time
import urllib.request
from mock_session import free_port, wait_for

class Handler(http.server.BaseHTTPRequestHandler):
    acknowledge=True
    requests=[]
    def log_message(self,*_): pass
    def do_POST(self):
        req=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        cockpit='private cockpit conversation' in req['messages'][0]['content']
        pilot='fictional pilot' in req['messages'][0]['content'] and not cockpit
        ctx=json.loads(req['messages'][1]['content'])
        self.requests.append(('cockpit' if cockpit else 'pilot' if pilot else 'controller',ctx))
        if 'decision' in ctx:
            d=ctx['decision'];pilot=ctx['role']=='pilot_readback'
            answer={'decision_id':d['id'],'flight_id':d['flight_id'],'route_id':d['route_id'],'callsign':ctx['aircraft']['observation']['callsign'],'action':d['action'],'choice':'readback' if pilot else 'approve','reason':'mock ground clearance'}
        elif cockpit:
            answer={'speak':True,'callsign':'CASCADE21','text':'Positive rate.'}
        elif pilot:
            answer={'speak':True,'callsign':'CASCADE21','text':'cleared for takeoff, CASCADE21','acknowledged':self.acknowledge}
        elif ctx['traffic'][0]['takeoff_cleared']:
            answer={'speak':False,'callsign':'','text':'','takeoff_clearance':False}
        else:
            answer={'speak':True,'callsign':'CASCADE21','text':'CASCADE21, runway 10L, cleared for takeoff','takeoff_clearance':True}
        data=json.dumps({'choices':[{'message':{'content':json.dumps(answer)}}]}).encode()
        self.send_response(200);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(data)));self.end_headers();self.wfile.write(data)

def run_case(mode):
    root=Path(__file__).resolve().parents[1]
    Handler.acknowledge=mode!='bad_readback'
    Handler.requests=[]
    model=http.server.ThreadingHTTPServer(('127.0.0.1',0),Handler)
    thread=threading.Thread(target=model.serve_forever,daemon=True);thread.start()
    with tempfile.TemporaryDirectory() as tmp:
        port=free_port();base=f'http://127.0.0.1:{port}'
        env=os.environ.copy()
        for key in ('SHADOW_LANDING','SHADOW_CIRCUIT','SHADOW_TOWER_CONTROLLER','SHADOW_LLM_ENDPOINT','SHADOW_LLM_MODEL','SHADOW_LLM_KEY'): env.pop(key,None)
        env.update({'SHADOW_TELEMETRY':'departure','SHADOW_LISTEN':f'127.0.0.1:{port}',
                    'SHADOW_DATA_DIR':tmp,'SHADOW_DEPARTURE_STEP_SECONDS':'15','SHADOW_ASSESS_SECONDS':'1',
                    'SHADOW_RADIO_INTERVAL_SECONDS':'0','SHADOW_TTS_PROVIDER':'none'})
        if mode!='no_model':
            env.update({'SHADOW_LLM_ENDPOINT':f'http://127.0.0.1:{model.server_port}/chat','SHADOW_LLM_MODEL':'mock'})
        child=subprocess.Popen([str(root/'target/debug/shadow-tower')],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        def get(path):
            with urllib.request.urlopen(base+path,timeout=2) as r:return json.load(r)
        try:
            start=wait_for(lambda:(s if (s:=get('/state')['snapshot'])['aircraft'] else None))
            expected_trajectory = {'kind':'openap', 'requested_aircraft':'a320', 'resolved_aircraft':'a320'} if env.get('SHADOW_OPENAP_DATA_DIR') else {'kind':'scripted'}
            assert start['trajectory']==expected_trajectory
            flight_id=start['flight_id']; assert flight_id
            assert start['schedule']['flights'][0]['direction']=='departure'
            if mode!='ok':
                time.sleep(3)
                held=get('/state')['snapshot']
                assert held['aircraft'][0]['observation']['on_ground']
                assert not held['aircraft'][0]['takeoff_cleared']
                assert held['aircraft'][0]['inferred_phase'] in (('at gate','taxiing','on runway') if env.get('SHADOW_TAXI_DEMO')=='1' else ('on runway',))
                assert not any(e['kind']=='takeoff_clearance_accepted' for e in get('/flights/'+flight_id+'/events'))
            else:
                expected_status = 'OpenAP departure complete' if env.get('SHADOW_OPENAP_DATA_DIR') else 'Scripted departure complete'
                done=wait_for(lambda:(s if (s:=get('/state')['snapshot'])['status'].startswith(expected_status) else None),seconds=25)
                assert not done['playing'] and not done['aircraft'][0]['observation']['on_ground']
                assert done['runway_occupancy']=='10L CLEAR · SIMULATED'
                assert done['aircraft'][0]['inferred_phase']=='departure complete'
                cockpit=wait_for(lambda:(s['cockpit_transmissions'][0] if (s:=get('/state')['snapshot'])['cockpit_transmissions'] else None),seconds=5)
                assert cockpit['text']=='Positive rate.' and cockpit['audio_status']=='unconfigured'
                assert not any(t['text']=='Positive rate.' for t in get('/state')['snapshot']['transmissions'])
                events=get('/flights/'+flight_id+'/events')
                assert events[0]['details']['seconds_per_tick']==15
                if env.get('SHADOW_TAXI_DEMO')=='1':
                    assert events[0]['details']['ground_route']=='fictional-demo-v1'
                    assert events[0]['details']['ready_tick'] > events[0]['details']['release_tick']
                assert events[0]['details']['trajectory']==expected_trajectory
                assert [e['kind'] for e in events].count('cockpit_transmission')==1
                phases=[e['details']['phase'] for e in events if e['kind']=='departure_phase']
                expected_phases=(['at gate','taxiing'] if env.get('SHADOW_TAXI_DEMO')=='1' else [])+['on runway','takeoff roll','initial climb','climb out','departure complete']
                assert phases==expected_phases, phases
                expected_occupancy=([False] if env.get('SHADOW_TAXI_DEMO')=='1' else [])+[True,False]
                assert [e['details']['occupied'] for e in events if e['kind']=='runway_occupancy']==expected_occupancy
                kinds=[e['kind'] for e in events]; assert kinds.count('takeoff_clearance_accepted')==1
                accepted=next(e for e in events if e['kind']=='takeoff_clearance_accepted')
                assert accepted['details']['action']=={'version':1,'tick':accepted['tick'],'action':'grant_takeoff_clearance'}
                pilot_id=events[0]['details']['pilot_id']
                controller_view=next(ctx for role,ctx in Handler.requests if role=='controller')
                pilot_view=next(ctx for role,ctx in Handler.requests if role=='pilot')
                assert controller_view['pilot_identity'] is None and controller_view['traffic']
                assert pilot_view['pilot_identity']=={'id':pilot_id,'flight_id':flight_id}
                assert pilot_view['traffic']==[] and pilot_view['aircraft']['observation']['callsign']=='CASCADE21'
                assert pilot_view['recent_simulated_transmissions'][-1]['speaker']=='controller'
                assert pilot_view['runway_occupancy']=='10L OCCUPIED · SIMULATED'
                cockpit_view=next(ctx for role,ctx in Handler.requests if role=='cockpit')
                assert cockpit_view['pilot_identity']==pilot_view['pilot_identity']
                assert cockpit_view['event']=='initial climb' and 'traffic' not in cockpit_view
                assert cockpit_view['recent_cockpit']==[]
                assert not any('recent_cockpit' in ctx for role,ctx in Handler.requests if role=='controller')
                clearance=kinds.index('takeoff_clearance_accepted')
                assert [e['details']['speaker'] for e in events[:clearance] if e['kind']=='radio_transmission'][-2:]==['controller','pilot']
                takeoff_phase=next(i for i,e in enumerate(events) if e['kind']=='departure_phase' and e['details']['phase']=='takeoff roll')
                assert clearance < takeoff_phase
                if env.get('SHADOW_TAXI_DEMO')=='1':
                    runway_phase=next(i for i,e in enumerate(events) if e['kind']=='departure_phase' and e['details']['phase']=='on runway')
                    assert runway_phase < clearance
                request=urllib.request.Request(base+'/control/reset',data=b'',method='POST')
                with urllib.request.urlopen(request,timeout=5) as response: assert response.status==204
                fresh=get('/state')['snapshot']
                assert fresh['trajectory']==expected_trajectory
                assert fresh['flight_id']!=flight_id and fresh['generation']>done['generation'] and fresh['playing']
                assert get('/flights/'+flight_id+'/events')==events
                new_events=get('/flights/'+fresh['flight_id']+'/events')
                assert new_events[0]['details']['pilot_id']!=pilot_id
                assert new_events[0]['details']['trajectory']==expected_trajectory
        finally:
            child.terminate()
            try:child.wait(timeout=5)
            except subprocess.TimeoutExpired:child.kill();child.wait()
    model.shutdown();model.server_close();thread.join()

if __name__=='__main__':
    for case in ('no_model','bad_readback','ok'):run_case(case)
    print('PASS: departure waits for valid AI clearance and pilot readback, then takes off and records phases')
