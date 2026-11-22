"""Exercise scenario switching and unavailable OpenAP data through HTTP."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import urllib.error
import urllib.request
from mock_session import free_port, wait_for

root = Path(__file__).resolve().parents[1]

def run(data_dir):
    with tempfile.TemporaryDirectory() as tmp:
        port = free_port()
        base = f'http://127.0.0.1:{port}'
        env = os.environ.copy()
        for key in ('SHADOW_OPENAP_DATA_DIR', 'SHADOW_LLM_ENDPOINT', 'SHADOW_LLM_MODEL', 'SHADOW_LLM_KEY'):
            env.pop(key, None)
        env.update({'SHADOW_TELEMETRY': 'synthetic', 'SHADOW_LISTEN': f'127.0.0.1:{port}', 'SHADOW_DATA_DIR': tmp, 'SHADOW_TTS_PROVIDER': 'none'})
        if data_dir:
            env['SHADOW_OPENAP_DATA_DIR'] = data_dir
        child = subprocess.Popen([str(root / 'target/debug/shadow-tower')], cwd=root, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        def get(path):
            with urllib.request.urlopen(base + path, timeout=2) as response:
                return json.load(response)
        def select(name):
            request = urllib.request.Request(base + '/control/scenario-' + name, data=b'', method='POST')
            try:
                with urllib.request.urlopen(request, timeout=5) as response:
                    return response.status
            except urllib.error.HTTPError as exc:
                return exc.code
        try:
            start = wait_for(lambda: get('/state')['snapshot'])
            assert start['mode'] == 'synthetic'
            assert start['openap_available'] == bool(data_dir)
            assert select('scripted') == 204
            scripted = get('/state')['snapshot']
            assert scripted['mode'] == 'departure' and scripted['trajectory']['kind'] == 'scripted'
            first_id = scripted['flight_id']
            if data_dir:
                assert select('openap') == 204
                selected = get('/state')['snapshot']
                assert selected['flight_id'] != first_id
                assert selected['trajectory']['kind'] == 'openap'
                assert get('/flights/' + selected['flight_id'] + '/events')[0]['details']['trajectory']['kind'] == 'openap'
            else:
                assert select('openap') == 400
                assert get('/state')['snapshot']['flight_id'] == first_id
            assert select('original') == 204
            restored = get('/state')['snapshot']
            assert restored['mode'] == 'synthetic' and restored['generation'] > scripted['generation']
        finally:
            child.terminate()
            try:
                child.wait(timeout=5)
            except subprocess.TimeoutExpired:
                child.kill(); child.wait()

if __name__ == '__main__':
    run(None)
    if os.getenv('SHADOW_OPENAP_DATA_DIR'):
        run(os.environ['SHADOW_OPENAP_DATA_DIR'])
    print('PASS: scenario switching, unavailable data, and fresh flight history')
