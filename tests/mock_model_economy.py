"""Full model-controlled loop: compact inputs and no idle tower assessments."""
import http.server
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import urllib.request
from mock_session import free_port, wait_for

calls = []

class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        context = json.loads(request['messages'][1]['content'])
        prompt = request['messages'][0]['content']
        assert len(request['messages'][1]['content']) < 8000
        if 'flight_plan' in context:
            plan = context['flight_plan']
            assert plan['context_version'] == 1
            assert plan['arrival_taxi']['id']
            assert 'waypoints' not in plan['airborne_route']
            assert 'provenance' not in plan['arrival_taxi']
        if context.get('aircraft'):
            assert 'trail' not in context['aircraft']
        if 'decision' in context:
            decision = context['decision']
            pilot = context['role'] == 'pilot_readback'
            calls.append((context['role'], decision['action']))
            reply = {key: decision[key] for key in ('decision_id', 'flight_id', 'route_id', 'action') if key in decision}
            reply.update(decision_id=decision['id'], callsign='CASCADE21',
                         choice='readback' if pilot else 'approve', reason='fixture approval')
        elif 'private cockpit conversation' in prompt:
            calls.append(('cockpit', 'initial climb'))
            reply = dict(speak=True, callsign='CASCADE21', text='Positive rate.')
        elif 'fictional pilot' in prompt:
            calls.append(('pilot', 'takeoff'))
            reply = dict(speak=True, callsign='CASCADE21', text='Planned circuit, cleared for takeoff, CASCADE21', acknowledged=True)
        else:
            aircraft = context['traffic'][0]
            assert not aircraft['takeoff_cleared'], 'redundant tower assessment after clearance'
            assert aircraft['inferred_phase'] == 'holding short'
            assert 'trail' not in aircraft
            calls.append(('tower', 'takeoff'))
            reply = dict(speak=True, callsign='CASCADE21', text='CASCADE21, runway 10L, cleared for takeoff, fly the planned circuit.', takeoff_clearance=True)
        body = json.dumps({'choices': [{'message': {'content': json.dumps(reply)}}]}).encode()
        self.send_response(200)
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)

root = Path(__file__).resolve().parents[1]
provider = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
thread = threading.Thread(target=provider.serve_forever, daemon=True)
thread.start()
try:
    with tempfile.TemporaryDirectory() as data:
        port = free_port()
        env = {key: value for key, value in os.environ.items() if not key.startswith('SHADOW_')}
        env.update(SHADOW_TELEMETRY='departure', SHADOW_TAXI_DEMO='configured',
                   SHADOW_CIRCUIT='1', SHADOW_LANDING='1', SHADOW_ARRIVAL_TAXI='1',
                   SHADOW_DEPARTURE_STEP_SECONDS='15', SHADOW_ASSESS_SECONDS='1',
                   SHADOW_RADIO_INTERVAL_SECONDS='0', SHADOW_TTS_PROVIDER='none',
                   SHADOW_DATA_DIR=data, SHADOW_LISTEN=f'127.0.0.1:{port}',
                   SHADOW_LLM_ENDPOINT=f'http://127.0.0.1:{provider.server_port}/chat', SHADOW_LLM_MODEL='mock')
        child = subprocess.Popen([str(root/'target/debug/shadow-tower')], cwd=root, env=env,
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        def get(path='/state'):
            with urllib.request.urlopen(f'http://127.0.0.1:{port}'+path, timeout=3) as response:
                return json.load(response)
        try:
            wait_for(lambda: get()['snapshot'])
            done = wait_for(lambda: (s if (s := get()['snapshot'])['aircraft'] and s['aircraft'][0]['inferred_phase'] == 'parked' else None), seconds=160)
            assert not done['playing']
            assert len(calls) == 11, calls
            for action in ('pushback', 'taxi', 'land', 'taxi_in'):
                assert sum(a == action for _, a in calls) == 2, calls
            assert calls.count(('tower', 'takeoff')) == calls.count(('pilot', 'takeoff')) == 1
            assert calls.count(('cockpit', 'initial climb')) == 1
            events = get(f"/flights/{done['flight_id']}/events")
            accepted = [e for e in events if e['kind'].endswith('_accepted')]
            assert len(accepted) == 5
            assert all(e['details'].get('decision', e['details'])['controller'] == 'model' for e in accepted)
            assert done['departure_progress']['parked_tick'] is not None
        finally:
            child.terminate()
            child.wait(timeout=5)
finally:
    provider.shutdown()
    provider.server_close()
    thread.join()
print('PASS: full round trip, compact contexts, all model permissions, exactly 11 calls, no idle assessments')
