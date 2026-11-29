"""One shared airport loop; fresh flight permissions and preserved history."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
import urllib.request
from mock_session import free_port, wait_for

root = Path(__file__).resolve().parents[1]
with tempfile.TemporaryDirectory() as tmp:
    port = free_port()
    base = f'http://127.0.0.1:{port}'
    env = os.environ.copy()
    for key in ('SHADOW_OPENAP_DATA_DIR', 'SHADOW_LLM_ENDPOINT', 'SHADOW_LLM_MODEL', 'SHADOW_LLM_KEY'):
        env.pop(key, None)
    env.update(SHADOW_TELEMETRY='departure', SHADOW_TAXI_DEMO='c12',
               SHADOW_CIRCUIT='1', SHADOW_LANDING='1', SHADOW_ARRIVAL_TAXI='1',
               SHADOW_GROUND_CONTROLLER='scripted', SHADOW_TOWER_CONTROLLER='scripted',
               SHADOW_TURNAROUND_SECONDS='5', SHADOW_DEPARTURE_STEP_SECONDS='15',
               SHADOW_LISTEN=f'127.0.0.1:{port}', SHADOW_DATA_DIR=tmp,
               SHADOW_ASSESS_SECONDS='1', SHADOW_RADIO_INTERVAL_SECONDS='0',
               SHADOW_TTS_PROVIDER='none')
    child = subprocess.Popen([str(root/'target/debug/shadow-tower')], cwd=root,
                             env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    def get(path='/state'):
        with urllib.request.urlopen(base+path, timeout=3) as r:
            return json.load(r)
    def post(action):
        with urllib.request.urlopen(urllib.request.Request(base+'/control/'+action, data=b'', method='POST'), timeout=3):
            pass
    try:
        initial = wait_for(lambda: get()['snapshot'])
        fid = initial['flight_id']
        parked = wait_for(lambda: (s if (s:=get()['snapshot'])['departure_progress']['parked_tick'] is not None else None), seconds=160)
        assert parked['playing'] and 'next departure' in parked['status']
        assert parked['runway_occupancy']=='10L CLEAR · SIMULATED'
        # Pausing freezes the turnaround too; no background reset under an operator.
        post('pause')
        time.sleep(6)
        assert get()['snapshot']['flight_id']==fid
        old_progress = get(f'/flights/{fid}/progress')
        post('start')
        next_flight = wait_for(lambda: (s if (s:=get()['snapshot'])['flight_id']!=fid else None), seconds=10)
        new_id = next_flight['flight_id']
        assert get()['snapshot']['flight_id']==new_id  # Another viewer sees the same flight.
        assert next_flight['flight_plan']['id']!=initial['flight_plan']['id']
        assert next_flight['departure_progress']['parked_tick'] is None
        assert next_flight['departure_progress']['touchdown_tick'] is None
        assert get(f'/flights/{fid}/progress')==old_progress
        def fresh_acceptance():
            events = get(f'/flights/{new_id}/events')
            return events if any(e['kind']=='ground_decision_accepted' for e in events) else None
        events = wait_for(fresh_acceptance)
        accepted = [e for e in events if e['kind']=='ground_decision_accepted']
        assert accepted[0]['details']['decision']['action']=='pushback'
        assert accepted[0]['details']['decision']['flight_id']==new_id
        assert not any(e['kind']=='arrival_taxi_decision_accepted' for e in events)
    finally:
        child.terminate()
        child.wait(timeout=5)
print('PASS: shared turnaround, pause/resume, fresh flight and permissions, preserved history')
