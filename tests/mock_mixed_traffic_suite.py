"""Exercise repeated model evaluations against a local provider, without paid calls.

Build mixed_traffic_suite, then pass an exported mixed-traffic scenario as argv[1].
"""
import http.server
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading

ROOT = Path(__file__).resolve().parents[1]
requests = []
mode = 'valid'


class Provider(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        payload = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        assert self.headers['Authorization'] == 'Bearer test-only-secret'
        assert payload['temperature'] == 0
        observation = json.loads(payload['messages'][1]['content'])
        assert observation['schema'] == 'airport_graph_v3'
        assert 'expected_complete' not in payload['messages'][1]['content']
        assert 'required_release_before_landing' not in payload['messages'][1]['content']
        assert len(payload['messages'][1]['content'].encode()) <= 65536
        requests.append(payload['messages'][0]['content'])
        index = next(i for i, check in enumerate(observation['clearance_checks']) if check['allowed'])
        reply = json.dumps({'order': [index], 'reason': 'mock first available'})
        if mode == 'malformed':
            reply = 'not JSON'
        body = json.dumps({'usage': {'cost': 0.001}, 'choices': [
            {'finish_reason': 'stop', 'message': {'content': reply}}
        ]}).encode()
        self.send_response(200)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)


server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Provider)
threading.Thread(target=server.serve_forever, daemon=True).start()
try:
    with tempfile.TemporaryDirectory(prefix='shadow-mixed-suite-') as directory:
        directory = Path(directory)
        env = dict(os.environ, SHADOW_LLM_ENDPOINT=f'http://127.0.0.1:{server.server_port}/chat',
                   SHADOW_LLM_MODEL='offline-test', SHADOW_LLM_KEY='test-only-secret')
        base = [str(ROOT / 'target/release/examples/mixed_traffic_suite'),
                '--scenario', str(Path(sys.argv[1]).resolve())]

        def run(output, *args, success=True, environment=env):
            result = subprocess.run(base + ['--output', str(output), *args],
                                    cwd=ROOT, env=environment, capture_output=True, text=True)
            assert (result.returncode == 0) == success, result.stderr
            return result

        output = directory / 'models'
        run(output, '--controller', 'model', '--repeats', '2')
        rows = json.loads((output / 'summary.json').read_text())
        assert len(rows) == 10 and all(row['passed'] for row in rows)
        assert sum(row['calls'] for row in rows) == len(requests)
        assert len(set(requests)) == 1, 'prompt changed between trials'
        for row in rows:
            stem = f"{row['case']['id']}.run-{row['repetition']}"
            benchmark = json.loads((output / f'{stem}.json').read_text())
            assert row['model'] == 'offline-test' and row['controller'] == 'model'
            assert abs(row['reported_cost_usd'] - row['calls'] * 0.001) < 1e-9
            assert row['all_journals_replay_verified']
            assert benchmark['instruction'] == requests[0]
            assert json.loads((output / f'{stem}.summary.json').read_text()) == row
            provider = (output / f'{stem}.provider.json').read_text()
            assert 'test-only-secret' not in provider
            if row['repetition'] == 2:
                first = (output / f"{row['case']['id']}.run-1.json").read_bytes()
                assert first == (output / f'{stem}.json').read_bytes(), 'trial state leaked'
        before = len(requests), (output / 'summary.json').read_bytes()
        run(output, '--controller', 'model', success=False)
        assert before == (len(requests), (output / 'summary.json').read_bytes())
        for args in [('--repeats', '0'), ('--repeats', '11'),
                     ('--controller', 'typo'), ('--case', 'missing')]:
            invalid = directory / 'invalid'
            run(invalid, *args, success=False)
            assert not invalid.exists() and len(requests) == before[0]
        offline_env = dict(env, SHADOW_LLM_ENDPOINT='invalid endpoint')
        run(directory / 'offline', '--case', 'late-arrival', environment=offline_env)
        assert len(requests) == before[0], 'offline mode contacted provider'
        mode = 'malformed'
        failed = directory / 'failed'
        run(failed, '--controller', 'model', '--case', 'late-arrival', success=False)
        failure = json.loads((failed / 'summary.json').read_text())[0]
        assert not failure['passed'] and failure['stop_reason'] == 'invalid_reply'
        assert failure['calls'] == 1 and (failed / 'late-arrival.provider.json').exists()
        assert len(requests) == before[0] + 1, 'failure retried or fell back'
        print('PASS: ten fresh model trials, expected incomplete cases, unchanged prompt, cost audit, '
              'no expectation leakage, offline default, preflight/overwrite protection and failed-trial evidence')
finally:
    server.shutdown()
    server.server_close()
