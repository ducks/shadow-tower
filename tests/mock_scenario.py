"""Exercise the scheduled arrival lifecycle without external services."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import urllib.request
from mock_session import free_port, wait_for

root=Path(__file__).resolve().parents[1]
with tempfile.TemporaryDirectory() as tmp:
    port=free_port(); base=f'http://127.0.0.1:{port}'
    env=os.environ.copy()
    for key in ('SHADOW_LLM_ENDPOINT','SHADOW_LLM_MODEL','SHADOW_LLM_KEY'):
        env.pop(key,None)
    env.update({'SHADOW_TELEMETRY':'simulation','SHADOW_LISTEN':f'127.0.0.1:{port}',
                'SHADOW_DATA_DIR':tmp,'SHADOW_SIM_WINDOW_SECONDS':'4','SHADOW_SIM_SPAWN_SECONDS':'2','SHADOW_TTS_PROVIDER':'none'})
    child=subprocess.Popen([str(root/'target/debug/shadow-tower')],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    def get(path):
        with urllib.request.urlopen(base+path, timeout=2) as r:return json.load(r)
    try:
        overlap=wait_for(lambda:(s if len((s:=get('/state')['snapshot'])['aircraft'])==2 else None),seconds=10)
        assert len({a['flight_id'] for a in overlap['aircraft']}) == 2
        assert sum(f['status']=='in simulation' for f in overlap['schedule']['flights']) == 2
        done=wait_for(lambda:(s if 'scenario complete' in (s:=get('/state')['snapshot'])['status'].lower() else None),seconds=20)
        assert not done['playing']
        assert all(f['status']=='observation window ended' for f in done['schedule']['flights'])
        flights=get('/flights'); assert len(flights)==4
        assert {f['callsign'] for f in flights}=={'CASCADE21','COLUMBIA42','TIMBER73','CASCADE84'}
        for f in flights:
            events=get('/flights/'+f['id']+'/events')
            assert [e['kind'] for e in events]==['flight_created','observation_window_ended']
            assert 'landing not simulated' in events[-1]['details']['reason']
            assert events[0]['details']['origin'] and events[0]['details']['scheduled_local']
        print('PASS: overlapping arrivals retain separate IDs and persist without claiming landings')
    finally:
        child.terminate()
        try: child.wait(timeout=5)
        except subprocess.TimeoutExpired: child.kill();child.wait()
