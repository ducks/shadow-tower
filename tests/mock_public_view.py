"""Public viewers cannot mutate a shared airport; its server-side loop continues."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import urllib.error
import urllib.request
from mock_session import free_port, wait_for

ROOT = Path(__file__).resolve().parents[1]
COMMANDS = ('start','pause','reset','save','replay','imagine',
            'scenario-original','scenario-scripted','scenario-openap','unknown','%72eset')

def run(view_only):
    with tempfile.TemporaryDirectory() as tmp:
        port=free_port()
        base=f'http://127.0.0.1:{port}'
        env={k:v for k,v in os.environ.items() if not k.startswith('SHADOW_')}
        env.update(SHADOW_VIEW_ONLY='1' if view_only else '0',
                   SHADOW_TELEMETRY='departure',SHADOW_TAXI_DEMO='configured',
                   SHADOW_CIRCUIT='1',SHADOW_LANDING='1',SHADOW_ARRIVAL_TAXI='1',
                   SHADOW_TURNAROUND_SECONDS='2',SHADOW_DEPARTURE_STEP_SECONDS='15',
                   SHADOW_GROUND_CONTROLLER='scripted',SHADOW_TOWER_CONTROLLER='scripted',
                   SHADOW_ASSESS_SECONDS='1',SHADOW_RADIO_INTERVAL_SECONDS='0',
                   SHADOW_TTS_PROVIDER='none',SHADOW_LISTEN=f'127.0.0.1:{port}',SHADOW_DATA_DIR=tmp)
        child=subprocess.Popen([str(ROOT/'target/debug/shadow-tower')],cwd=ROOT,env=env,
                               stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        def get(path='/state'):
            with urllib.request.urlopen(base+path,timeout=4) as r:return json.load(r)
        def post(command):
            request=urllib.request.Request(base+'/control/'+command,data=b'',method='POST',
                                           headers={'Origin':'https://unrelated.example'})
            try:
                with urllib.request.urlopen(request,timeout=4) as r:return r.status
            except urllib.error.HTTPError as e:return e.code
        try:
            first=wait_for(lambda:get()['snapshot'])
            with urllib.request.urlopen(base) as r:html=r.read().decode()
            assert ('hx-post=' not in html) is view_only
            assert ('class="scenario-panel"' not in html) is view_only
            for control in ['map-in','map-out','map-fit','map-circuit','audio-toggle']:
                assert f'id="{control}"' in html
            if not view_only:
                assert post('pause')==204
                assert not get()['snapshot']['playing']
                assert post('start')==204
                return
            assert 'Everyone watches the same flights' in html
            for command in COMMANDS:assert post(command)==403,command
            after=get()['snapshot']
            assert after['flight_id']==first['flight_id'] and after['generation']==first['generation']
            assert after['playing']
            assert not (Path(tmp)/'session.json').exists()
            assert not (Path(tmp)/'derived-session.json').exists()
            assert get('/flights')
            fid=first['flight_id']
            assert get(f'/flights/{fid}/events')
            assert isinstance(get(f'/flights/{fid}/progress'),dict)
            with urllib.request.urlopen(base+'/events',timeout=4) as r:
                assert 'text/event-stream' in r.headers['Content-Type']
                while True:
                    line=r.readline().decode()
                    if line.startswith('data:'):
                        assert json.loads(line[5:])['flight_id']==fid
                        break
            next_flight=wait_for(lambda:(s if (s:=get()['snapshot'])['flight_id']!=fid else None),seconds=160)
            assert next_flight['playing'] and get()['snapshot']['flight_id']==next_flight['flight_id']
            assert get(f'/flights/{fid}/progress')['parked_tick'] is not None
            assert post('reset')==403
            assert get()['snapshot']['flight_id']==next_flight['flight_id']
        finally:
            child.terminate()
            child.wait(timeout=5)

run(False)
run(True)
print('PASS: public controls denied, viewer UI/read endpoints/SSE retained, automatic loop continues, local controls unchanged')
