"""Verify the departure remains scheduled until its simulation release tick."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import urllib.request
from mock_session import free_port, wait_for

root = Path(__file__).resolve().parents[1]
with tempfile.TemporaryDirectory() as tmp:
    port = free_port()
    base = f'http://127.0.0.1:{port}'
    env = os.environ.copy()
    for name in ('SHADOW_OPENAP_DATA_DIR', 'SHADOW_LLM_ENDPOINT', 'SHADOW_LLM_MODEL', 'SHADOW_LLM_KEY'):
        env.pop(name, None)
    env.update({'SHADOW_TELEMETRY':'departure', 'SHADOW_DEPARTURE_RELEASE_TICK':'5', 'SHADOW_LISTEN':f'127.0.0.1:{port}', 'SHADOW_DATA_DIR':tmp, 'SHADOW_TTS_PROVIDER':'none'})
    process = subprocess.Popen([str(root/'target/debug/shadow-tower')], cwd=root, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    def get(path):
        with urllib.request.urlopen(base+path, timeout=2) as response:
            return json.load(response)
    def before_release():
        state = get('/state')['snapshot']
        assert state['tick'] < 5 and not state['aircraft']
        assert state['runway_occupancy'] is None
        assert state['schedule']['flights'][0]['status'] == 'scheduled'
        assert state['schedule']['flights'][0]['scheduled_local'] == 'T + 5 ticks'
        return state
    try:
        initial = wait_for(before_release)
        events = get('/flights/'+initial['flight_id']+'/events')
        assert events[0]['details']['release_tick'] == 5
        released = wait_for(lambda: (s if (s:=get('/state')['snapshot'])['aircraft'] else None), seconds=10)
        assert released['tick'] >= 5
        assert released['aircraft'][0]['inferred_phase'] == 'on runway'
        assert released['runway_occupancy'] == '10L OCCUPIED · SIMULATED'
        request = urllib.request.Request(base+'/control/reset', data=b'', method='POST')
        with urllib.request.urlopen(request, timeout=3) as response:
            assert response.status == 204
        reset = before_release()
        assert reset['flight_id'] != initial['flight_id']
        assert get('/flights/'+reset['flight_id']+'/events')[0]['details']['release_tick'] == 5
    finally:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill(); process.wait()
print('PASS: scheduled departure releases at its tick and resets')
