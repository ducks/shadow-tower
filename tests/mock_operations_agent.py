"""Exercise the benchmark's real HTTP adapter without a model or credentials.
Run after: cargo build --example airport_agent --locked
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


class Provider(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        payload = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        assert self.headers['Authorization'] == 'Bearer offline-test'
        observation = json.loads(payload['messages'][1]['content'])
        requests.append(payload)
        reply = json.dumps({'order': list(range(len(observation['pending_requests']))),
                            'reason': 'Offline stable-order controller'})
        body = json.dumps({'model': 'offline-test', 'usage': {'total_tokens': 1},
                           'choices': [{'finish_reason': 'stop', 'message': {'content': reply}}]}).encode()
        self.send_response(200)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)


server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Provider)
thread = threading.Thread(target=server.serve_forever, daemon=True)
thread.start()
try:
    with tempfile.TemporaryDirectory() as directory:
        output = Path(directory) / 'benchmark.json'
        env = dict(os.environ, SHADOW_LLM_ENDPOINT=f'http://127.0.0.1:{server.server_port}/chat/completions',
                   SHADOW_LLM_MODEL='offline-test', SHADOW_LLM_KEY='offline-test')
        command = [str(ROOT / 'target/debug/examples/airport_agent'), '--output', str(output)]
        subprocess.run(command, env=env, cwd=ROOT, check=True)
        artifact = json.loads(output.read_text())
        benchmark = artifact['benchmark']
        assert benchmark['agent'] == benchmark['baseline']
        assert benchmark['agent']['complete']
        assert benchmark['agent']['final_tick'] == 44
        assert benchmark['agent_journal'] == benchmark['baseline_journal']
        assert len(artifact['provider']['responses']) == len(requests)
        before = output.read_bytes(), len(requests)
        result = subprocess.run(command, env=env, cwd=ROOT, capture_output=True)
        assert result.returncode != 0
        assert (output.read_bytes(), len(requests)) == before
        assert benchmark['resource_aware_baseline']['held_requests'] == 0
        assert benchmark['resource_aware_baseline']['final_tick'] == 44
        suite_output = Path(directory) / 'suite'
        subprocess.run([sys.executable, str(ROOT / 'tools/benchmark_operations.py'),
                        '--output', str(suite_output), '--workers', '2'], env=env, cwd=ROOT,
                       check=True, stdout=subprocess.DEVNULL)
        rows = json.loads((suite_output / 'summary.json').read_text())
        assert len(rows) == 15
        for row in rows:
            assert row['agent']['complete'] == row['expected_complete']
            assert row['resource_aware_baseline']['held_requests'] == 0
            assert row['calls'] <= 24
        manifest = json.loads((suite_output / 'manifest.json').read_text())
        assert 'SHADOW_LLM_KEY' not in manifest['provider']
        print('HTTP adapter, exact baseline comparison, audit, and overwrite protection passed.')
finally:
    server.shutdown()
    server.server_close()
