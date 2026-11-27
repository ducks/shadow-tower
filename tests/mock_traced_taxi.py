"""Exercise traced taxi, held clearance, lineup, departure and saved evidence."""
import http.server
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import time
import urllib.request
from mock_departure import Handler
from mock_session import free_port, wait_for

root = Path(__file__).resolve().parents[1]
taxi_mode = os.environ.get('TEST_TAXI_MODE', 'traced')
assert taxi_mode in ('traced', 'c12')
Handler.acknowledge = False
Handler.requests = []
model = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
thread = threading.Thread(target=model.serve_forever, daemon=True)
thread.start()
try:
    with tempfile.TemporaryDirectory() as tmp:
        port = free_port()
        base = f'http://127.0.0.1:{port}'
        env = os.environ.copy()
        for key in ('SHADOW_CIRCUIT','SHADOW_TOWER_CONTROLLER','SHADOW_LANDING','SHADOW_OPENAP_DATA_DIR', 'SHADOW_LLM_KEY', 'SHADOW_DEPARTURE_RELEASE_TICK', 'SHADOW_GROUND_CONTROLLER'):
            env.pop(key, None)
        env.update(SHADOW_TELEMETRY='departure', SHADOW_TAXI_DEMO=taxi_mode,
                   SHADOW_DATA_DIR=tmp, SHADOW_LISTEN=f'127.0.0.1:{port}',
                   SHADOW_DEPARTURE_STEP_SECONDS='15', SHADOW_ASSESS_SECONDS='1',
                   SHADOW_RADIO_INTERVAL_SECONDS='0', SHADOW_TTS_PROVIDER='none',
                   SHADOW_LLM_MODEL='mock', SHADOW_LLM_ENDPOINT=f'http://127.0.0.1:{model.server_port}/chat')
        child = subprocess.Popen([str(root/'target/debug/shadow-tower')], cwd=root, env=env,
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        def get(path):
            with urllib.request.urlopen(base+path, timeout=3) as response:
                return json.load(response)
        try:
            def held():
                s = get('/state')['snapshot']
                return s if s['aircraft'] and s['aircraft'][0]['inferred_phase'] == 'holding short' else None
            state = wait_for(held, seconds=55 if taxi_mode == "c12" else 15)
            fid = state['flight_id']
            time.sleep(3)
            again = held()
            assert again and not again['aircraft'][0]['takeoff_cleared']
            assert again['runway_occupancy'] == '10L CLEAR · SIMULATED'
            for axis in ('latitude', 'longitude'):
                assert state['aircraft'][0]['observation'][axis] == again['aircraft'][0]['observation'][axis]
            created = get(f'/flights/{fid}/events')[0]['details']
            assert created['ground_route'] == get('/state')['airport']['taxi_trace']
            Handler.acknowledge = True
            wait_for(lambda: get('/state')['snapshot']['status'].startswith('Scripted departure complete'), seconds=30)
            events = get(f'/flights/{fid}/events')
            phases = [e['details']['phase'] for e in events if e['kind'] == 'departure_phase']
            for phase in (['pushing back'] if taxi_mode == 'c12' else []) + ['taxiing', 'holding short', 'lining up', 'takeoff roll', 'departure complete']:
                assert phase in phases, phases
            assert phases.index('holding short') < phases.index('lining up') < phases.index('takeoff roll')
            accepted = next(e for e in events if e['kind'] == 'takeoff_clearance_accepted')
            occupied = next(e for e in events if e['kind'] == 'runway_occupancy' and e['details']['occupied'])
            assert occupied['tick'] >= accepted['tick']
            with urllib.request.urlopen(urllib.request.Request(base+'/control/save', data=b'', method='POST')):
                pass
            saved = json.loads((Path(tmp)/'session.json').read_text())
            assert saved['airport']['taxi_trace'] == created['ground_route']
            if taxi_mode == 'c12':
                assert created['ground_route']['route_id'] == 'kpdx-c12-k1-departure-v1'
                assert saved['airport']['taxi_trace']['pushback']
                assert saved['airport']['context']['features']
        finally:
            child.terminate()
            child.wait(timeout=5)
finally:
    model.shutdown()
    model.server_close()
    thread.join()
print('PASS: traced taxi holds for valid readback, lines up, departs, and preserves source geometry')
