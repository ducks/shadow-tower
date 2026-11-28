"""Offline scripted clearance, C12 departure and rounded circuit; stop before approach."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
import urllib.request
from mock_session import free_port, wait_for

root=Path(__file__).resolve().parents[1]
custom=os.environ.get('TEST_ALTERNATE_AIRPORT')=='1'
arrival=custom or os.environ.get('TEST_ARRIVAL_TAXI')=='1'
landing=arrival or os.environ.get('TEST_LANDING')=='1'
with tempfile.TemporaryDirectory() as tmp:
    port=free_port();base=f'http://127.0.0.1:{port}'
    env=os.environ.copy()
    for key in ('SHADOW_LANDING','SHADOW_OPENAP_DATA_DIR','SHADOW_LLM_ENDPOINT','SHADOW_LLM_MODEL','SHADOW_LLM_KEY'):env.pop(key,None)
    env.update(SHADOW_TELEMETRY='departure',SHADOW_TAXI_DEMO='configured' if custom else 'c12',SHADOW_CIRCUIT='1',SHADOW_LANDING='1' if landing else '0',SHADOW_ARRIVAL_TAXI='1' if arrival else '0',SHADOW_GROUND_CONTROLLER='scripted',SHADOW_TOWER_CONTROLLER='scripted',
               SHADOW_DEPARTURE_RELEASE_TICK='5',SHADOW_DEPARTURE_STEP_SECONDS='15',SHADOW_LISTEN=f'127.0.0.1:{port}',SHADOW_DATA_DIR=tmp,
               SHADOW_ASSESS_SECONDS='1',SHADOW_RADIO_INTERVAL_SECONDS='0',SHADOW_TTS_PROVIDER='none')
    env.pop('SHADOW_TURNAROUND_SECONDS',None)
    env.pop('SHADOW_SCENARIO',None)
    if custom:env['SHADOW_SCENARIO']=str(root/'tests/fixtures/alternate-airport/scenario.json')
    child=subprocess.Popen([str(root/'target/debug/shadow-tower')],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    def get(path='/state'):
        with urllib.request.urlopen(base+path,timeout=3) as r:return json.load(r)
    def post(action):
        with urllib.request.urlopen(urllib.request.Request(base+'/control/'+action,data=b'',method='POST'),timeout=3):pass
    def phase(name):
        s=get()['snapshot'];return s if s['aircraft'] and s['aircraft'][0]['inferred_phase']==name else None
    def position(s):
        o=s['aircraft'][0]['observation'];return o['latitude'],o['longitude'],o['altitude_m']
    try:
        initial=wait_for(lambda:get()['snapshot']);plan=initial['flight_plan'];fid=initial['flight_id']
        runway=plan['planned_departure_runway']
        if custom:
            assert plan['departure_airport']==plan['destination_airport']=='XTS1'
            assert plan['departure_stand']=='B7' and runway=='16' and plan['callsign']=='TEST77'
            assert plan['radio']['facility']=='Testfield'
            with urllib.request.urlopen(base) as response:html=response.read().decode()
            assert 'Fictional Testfield' in html and '16 / 34' in html
            assert 'KPDX' not in html and 'Portland' not in html
        assert plan['circuit_enabled'] and plan['airborne_route']['turn_trim_m']==1500
        flying=wait_for(lambda:phase('flying circuit'),seconds=85)
        assert flying['playing'] and flying['aircraft'][0]['takeoff_cleared']
        assert flying['aircraft'][0]['observation']['on_ground'] is False
        post('pause');paused=get()['snapshot'];time.sleep(1.2);assert position(paused)==position(get()['snapshot']);post('start')
        done=wait_for(lambda:phase('parked' if arrival else 'landing complete' if landing else 'return entry reached'),seconds=110)
        assert not done['playing'] and done['aircraft'][0]['observation']['on_ground'] is landing
        assert done['runway_occupancy']==(f'{runway} OCCUPIED · SIMULATED' if landing and not arrival else f'{runway} CLEAR · SIMULATED')
        endpoint=plan['arrival_taxi']['taxi']['waypoints'][-1] if arrival else plan['landing_plan']['stop'] if landing else plan['airborne_route']['waypoints'][-1];actual=position(done)
        assert abs(actual[0]-endpoint['latitude_deg'])<1e-9 and abs(actual[1]-endpoint['longitude_deg'])<1e-9
        assert abs(actual[2]-endpoint.get('altitude_m_msl',plan.get('arrival_taxi',{}).get('elevation_m',10)))<1e-9
        progress=done['departure_progress'];assert progress==get(f'/flights/{fid}/progress')
        assert progress['completed_tick']<progress['circuit_started_tick']<progress['return_entry_tick']
        events=get(f'/flights/{fid}/events')
        if custom:
            assert done['aircraft'][0]['observation']['callsign']=='TEST77'
            for event in events:
                if 'runway' in event['details']:assert event['details']['runway']=='16'
                if event['kind']=='radio_transmission':
                    text=event['details']['text']
                    assert not any(old in text for old in ['Portland','10L','C12','K1','A4','CASCADE21']),text
            assert any('Testfield ground' in e['details'].get('text','') for e in events)
            assert any('via E2' in e['details'].get('text','') for e in events)
        if landing:
            land=[e for e in events if e['kind']=='landing_decision_accepted'];assert len(land)==1
            assert land[0]['details']['decision']['controller']=='scripted_baseline'
            assert land[0]['details']['result']['runway_reserved']
            assert progress['approach_started_tick']<progress['touchdown_tick']<progress['landing_complete_tick']
        if arrival:
            taxi=[e for e in events if e['kind']=='arrival_taxi_decision_accepted'];assert len(taxi)==1
            assert progress['landing_complete_tick']<=taxi[0]['tick']<progress['runway_vacated_tick']<progress['parked_tick']
            assert done['aircraft'][0]['observation']['velocity_ms']==0
        accepted=[e for e in events if e['kind']=='takeoff_clearance_accepted'];assert len(accepted)==1
        assert accepted[0]['details']['controller']=='scripted_baseline'
        assert accepted[0]['details']['airborne_route_id']==plan['airborne_route']['id']
        assert accepted[0]['tick']>=next(e['tick'] for e in events if e['kind']=='departure_phase' and e['details']['phase']=='holding short')
        radio=[e for e in events if e['kind']=='radio_transmission' and 'cleared for takeoff' in e['details']['text']]
        assert [e['details']['speaker'] for e in radio]==['controller','pilot']
        assert all(e['sequence']<accepted[0]['sequence'] and 'circuit' in e['details']['text'].lower() for e in radio)
        post('start');time.sleep(1.2);assert not get()['snapshot']['playing'];assert position(get()['snapshot'])==position(done)
        post('save');saved=json.loads((Path(tmp)/'session.json').read_text())
        if custom:
            assert saved['airport']['icao']=='XTS1'
            for frame in saved['frames']:
                for aircraft in frame['aircraft']:
                    obs=aircraft['observation']
                    assert abs(obs['latitude']-35.25)<1 and abs(obs['longitude']+106.5)<1
                    if obs['on_ground']:assert abs(obs['altitude_m']-250)<1e-8
        assert saved['frames'][-1]['flight_plan']==plan
        assert saved['frames'][-1]['departure_progress']==progress
        post('replay');wait_for(lambda:(s if (s:=get()['snapshot']).get('flight_plan')==plan and s['mode']=='replay' else None))
        post('reset');reset=get()['snapshot'];assert reset['flight_id']!=fid
        assert reset['departure_progress']['circuit_started_tick'] is None and reset['departure_progress']['return_entry_tick'] is None
        assert get(f'/flights/{fid}/progress')==progress
    finally:
        child.terminate();child.wait(timeout=5)
    env['SHADOW_TAXI_DEMO']='traced'
    bad=subprocess.run([str(root/'target/debug/shadow-tower')],cwd=root,env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=5)
    assert bad.returncode!=0
    assert (b'scenario has no traced taxi route' if custom else b'circuit execution requires the configured scripted departure route') in bad.stderr
print('PASS: scripted clearance/readback, rounded circuit, pause, recorded milestones, '+('alternate-airport exit and stand return' if custom else 'exit and return to C12' if arrival else 'landing and rollout' if landing else 'pre-approach stop')+', replay and reset')
