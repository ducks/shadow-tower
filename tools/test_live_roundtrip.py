#!/usr/bin/env python3
"""Opt-in, paid-provider test of one model-controlled airport round trip.

Requires SHADOW_LLM_ENDPOINT, SHADOW_LLM_MODEL, SHADOW_LLM_KEY in the environment.
Never loaded by the offline test suite. Records contain simulation prompts and
model replies, but no credentials. A local relay bounds requests and records usage.
"""
import argparse
import http.server
import json
import os
from pathlib import Path
import subprocess
import threading
import time
import urllib.error
import urllib.parse
import urllib.request


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--max-requests', type=int, default=40)
    parser.add_argument('--max-tokens', type=int, default=1024)
    parser.add_argument('--timeout', type=int, default=600)
    parser.add_argument('--binary', type=Path, default=Path('target/debug/shadow-tower'))
    args = parser.parse_args()
    if not 1 <= args.max_requests <= 100 or not 30 <= args.timeout <= 1200:
        parser.error('use 1–100 requests and a 30–1200 second timeout')
    if not 128 <= args.max_tokens <= 4096:
        parser.error('use a 128–4096 completion token allowance')
    endpoint = os.environ.get('SHADOW_LLM_ENDPOINT', '')
    model = os.environ.get('SHADOW_LLM_MODEL', '')
    key = os.environ.get('SHADOW_LLM_KEY', '')
    parsed = urllib.parse.urlsplit(endpoint)
    if parsed.scheme != 'https' or not parsed.hostname or parsed.username or parsed.password or parsed.query or parsed.fragment:
        parser.error('SHADOW_LLM_ENDPOINT must be an HTTPS URL without credentials/query/fragment')
    if not model or not key:
        parser.error('SHADOW_LLM_MODEL and SHADOW_LLM_KEY must be configured')
    root = Path(__file__).resolve().parents[1]
    binary = (root / args.binary).resolve()
    if not binary.is_file():
        parser.error('build the binary first: cargo build --locked')
    output = args.output.resolve()
    output.mkdir(mode=0o700, parents=True, exist_ok=False)
    (output / 'run.json').write_text(json.dumps({
        'model': model, 'endpoint': endpoint, 'max_requests': args.max_requests,
        'timeout_seconds': args.timeout, 'max_tokens': args.max_tokens, 'started_unix': time.time(),
    }, indent=2))
    stop = threading.Event()
    calls = []

    class Relay(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_POST(self):
            if stop.is_set() or len(calls) >= args.max_requests:
                stop.set()
                self.send_error(429, 'Live test request limit reached')
                return
            size = int(self.headers.get('Content-Length', '0'))
            if not 0 < size <= 1_000_000:
                self.send_error(400)
                return
            payload = json.loads(self.rfile.read(size))
            if payload.get('model') != model or not 0 < payload.get('max_tokens', 0) <= args.max_tokens:
                stop.set()
                self.send_error(400, 'Unexpected model or token limit')
                return
            entry = {'number': len(calls) + 1, 'request': payload, 'started_unix': time.time()}
            calls.append(entry)
            request = urllib.request.Request(endpoint, data=json.dumps(payload).encode(), headers={
                'Content-Type': 'application/json', 'Authorization': 'Bearer ' + key,
            })
            status = 502
            body = b'{"error":"Upstream request failed"}'
            try:
                with urllib.request.urlopen(request, timeout=48) as response:
                    status = response.status
                    body = response.read(1_000_001)
                if len(body) > 1_000_000:
                    raise ValueError('response exceeds test limit')
                entry['response'] = json.loads(body)
            except urllib.error.HTTPError as error:
                status = error.code
                entry['error'] = 'upstream HTTP ' + str(status)
                entry['upstream_error'] = error.read(32768).decode(errors='replace').replace(key, '[redacted]')
                entry['retry_after'] = error.headers.get('Retry-After')
                # Auth/payment failures must not produce repeated paid attempts.
                stop.set()
            except Exception as error:
                entry['error'] = type(error).__name__
                stop.set()
            # Abort repeated truncated responses instead of spending the whole
            # request budget on unusable completions. No automatic paid retry.
            if len(calls) >= 3 and all(
                any(choice.get('finish_reason') == 'length' for choice in call.get('response', {}).get('choices', []))
                for call in calls[-3:]
            ):
                entry['test_stop'] = 'three consecutive truncated completions'
                stop.set()
            entry['status'] = status
            entry['elapsed_seconds'] = round(time.time() - entry['started_unix'], 3)
            with (output / 'model-exchanges.jsonl').open('a') as log:
                log.write(json.dumps(entry) + '\n')
            self.send_response(status)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            try:
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError):
                pass

    relay = http.server.HTTPServer(('127.0.0.1', 0), Relay)
    thread = threading.Thread(target=relay.serve_forever, daemon=True)
    thread.start()
    # Ask the OS for a free application port, then release it for the child.
    import socket
    with socket.socket() as port_socket:
        port_socket.bind(('127.0.0.1', 0))
        port = port_socket.getsockname()[1]
    base = f'http://127.0.0.1:{port}'
    env = {k: v for k, v in os.environ.items() if not k.startswith(('SHADOW_', 'OPENROUTER_'))}
    env.update(
        SHADOW_TELEMETRY='departure', SHADOW_TAXI_DEMO='configured',
        SHADOW_CIRCUIT='1', SHADOW_LANDING='1', SHADOW_ARRIVAL_TAXI='1',
        SHADOW_DEPARTURE_STEP_SECONDS='15', SHADOW_ASSESS_SECONDS='5',
        SHADOW_RADIO_INTERVAL_SECONDS='3', SHADOW_TTS_PROVIDER='none',
        SHADOW_LISTEN=f'127.0.0.1:{port}', SHADOW_DATA_DIR=str(output / 'data'),
        SHADOW_LLM_ENDPOINT=f'http://127.0.0.1:{relay.server_port}/chat/completions',
        SHADOW_LLM_MODEL=model, SHADOW_LLM_MAX_TOKENS=str(args.max_tokens),
    )
    # The provider key stays in this relay; the simulation receives no key.
    def get(path):
        with urllib.request.urlopen(base + path, timeout=5) as response:
            return json.load(response)

    snapshot = None
    events = []
    failure = "run did not complete"
    process = None
    try:
        with (output / 'server.log').open('w') as log:
            process = subprocess.Popen([str(binary)], cwd=root, env=env, stdout=log, stderr=log)
            print(f'Model: {model}; test viewer: {base}; artifacts: {output}', flush=True)
            deadline = time.monotonic() + args.timeout
            previous = None
            while time.monotonic() < deadline:
                if process.poll() is not None:
                    raise RuntimeError('simulation exited; inspect server.log')
                if stop.is_set():
                    raise RuntimeError('provider failure, request limit, or repeated truncation; inspect model-exchanges.jsonl')
                try:
                    snapshot = get('/state')['snapshot']
                except (urllib.error.URLError, TimeoutError):
                    time.sleep(1)
                    continue
                aircraft = snapshot.get('aircraft', [])
                phase = aircraft[0]['inferred_phase'] if aircraft else 'starting'
                if phase != previous:
                    print(f'tick {snapshot.get("tick")}: {phase} ({len(calls)} model calls)', flush=True)
                    previous = phase
                if phase == 'parked':
                    break
                time.sleep(1)
            else:
                raise RuntimeError('round trip did not finish within the time limit')
            fid = snapshot['flight_id']
            events = get(f'/flights/{fid}/events')
            accepted = [e for e in events if e['kind'].endswith('_accepted')]
            for action in ('pushback', 'taxi', 'land', 'taxi_in'):
                matching = [e for e in accepted if e['details'].get('decision', {}).get('action') == action]
                assert len(matching) == 1, (action, matching)
                assert matching[0]['details']['decision']['controller'] == 'model'
            takeoff = [e for e in accepted if e['kind'] == 'takeoff_clearance_accepted']
            assert len(takeoff) == 1 and takeoff[0]['details']['controller'] == 'model'
            assert snapshot['departure_progress']['parked_tick'] is not None
            assert aircraft[0]['observation']['velocity_ms'] == 0
            assert not snapshot['playing']
            failure = None
            print('PASS: model-approved pushback, taxi, takeoff, landing, and taxi-in; parked at C12', flush=True)
    except BaseException as error:
        failure = str(error)
        raise
    finally:
        if process is not None and process.poll() is None:
            try:
                latest = get('/state')['snapshot']
                snapshot = latest
                if latest.get('flight_id'):
                    events = get(f'/flights/{latest["flight_id"]}/events')
            except Exception:
                pass
            process.terminate()
            process.wait(timeout=10)
        stop.set()
        relay.shutdown()
        relay.server_close()
        thread.join(timeout=50)
        (output / 'final-state.json').write_text(json.dumps(snapshot, indent=2))
        (output / 'flight-events.json').write_text(json.dumps(events, indent=2))
        costs = [c.get('response', {}).get('usage', {}).get('cost') for c in calls]
        (output / 'result.json').write_text(json.dumps({
            'passed': failure is None, 'failure': failure, 'model_calls': len(calls),
            'reported_cost_usd': sum(c for c in costs if isinstance(c, (float, int))),
            'cost_reported_for_all_calls': bool(costs) and all(isinstance(c, (float, int)) for c in costs),
        }, indent=2))


if __name__ == '__main__':
    main()
