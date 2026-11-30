"""Scheduled AI flights, repeated zero-call replay, recovery, and last-good fallback."""
import http.server
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.request
from mock_session import free_port, wait_for

calls = []
allow = True
class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_): pass
    def do_POST(self):
        req=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        ctx=json.loads(req['messages'][1]['content']);prompt=req['messages'][0]['content']
        calls.append(ctx)
        if 'decision' in ctx:
            d=ctx['decision'];pilot=ctx['role']=='pilot_readback'
            reply=dict(decision_id=d['id'],flight_id=d['flight_id'],route_id=d['route_id'],
                       action=d['action'],callsign='CASCADE21',choice='readback' if pilot else 'approve' if allow else 'hold',reason='fixture')
        elif 'private cockpit conversation' in prompt:
            reply=dict(speak=True,callsign='CASCADE21',text='Positive rate.')
        elif 'fictional pilot' in prompt:
            reply=dict(speak=True,callsign='CASCADE21',text='Planned circuit, cleared for takeoff, CASCADE21',acknowledged=True)
        else:
            reply=dict(speak=True,callsign='CASCADE21',text='CASCADE21, planned circuit, runway 10L, cleared for takeoff',takeoff_clearance=True)
        body=json.dumps({'choices':[{'message':{'content':json.dumps(reply)}}]}).encode()
        self.send_response(200);self.send_header('Content-Length',str(len(body)));self.end_headers();self.wfile.write(body)

root=Path(__file__).resolve().parents[1]
model=http.server.ThreadingHTTPServer(('127.0.0.1',0),Handler)
thread=threading.Thread(target=model.serve_forever,daemon=True);thread.start()
try:
    with tempfile.TemporaryDirectory() as tmp:
        data=Path(tmp);port=free_port();base=f'http://127.0.0.1:{port}'
        env={k:v for k,v in os.environ.items() if not k.startswith('SHADOW_')}
        env.update(SHADOW_TELEMETRY='departure',SHADOW_TAXI_DEMO='configured',SHADOW_CIRCUIT='1',
                   SHADOW_LANDING='1',SHADOW_ARRIVAL_TAXI='1',SHADOW_DEPARTURE_STEP_SECONDS='15',
                   SHADOW_ASSESS_SECONDS='1',SHADOW_RADIO_INTERVAL_SECONDS='0',SHADOW_TTS_PROVIDER='none',
                   SHADOW_DATA_DIR=tmp,SHADOW_LISTEN=f'127.0.0.1:{port}',SHADOW_VIEW_ONLY='1',
                   SHADOW_BROADCAST_INTERVAL_SECONDS='86400',SHADOW_BROADCAST_LIVE_TIMEOUT_SECONDS='300',
                   SHADOW_LLM_ENDPOINT=f'http://127.0.0.1:{model.server_port}/chat',SHADOW_LLM_MODEL='mock')
        child=None
        def start():
            return subprocess.Popen([str(root/'target/debug/shadow-tower')],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        def get(path='/state'):
            with urllib.request.urlopen(base+path,timeout=3) as r:return json.load(r)
        def state():return get()['snapshot']
        def stop():
            child.terminate();child.wait(timeout=5)
        try:
            # Bootstrap has no recording yet: interruptions must reserve the slot
            # without creating new flight rows or model calls on restart.
            bootstrap=data/'bootstrap-test';bootstrap.mkdir()
            env['SHADOW_DATA_DIR']=str(bootstrap)
            env['SHADOW_BROADCAST_LIVE_TIMEOUT_SECONDS']='15'
            allow=False
            child=start();wait_for(state)
            checkpoint=bootstrap/'broadcast-bootstrap.json'
            reserved=json.loads(checkpoint.read_text())
            assert reserved['next_live_at']>time.time()
            boot_rows=len(get('/flights'));assert boot_rows==1
            stop();before=len(calls)
            child=start();waiting=wait_for(state)
            assert waiting['mode']=='broadcast_wait'
            assert waiting['broadcast_program']['phase']=='waiting'
            assert len(get('/flights'))==boot_rows
            time.sleep(2);assert len(calls)==before
            stop()
            # A due bootstrap slot gets one attempt; timeout retains a durable
            # future slot even though there is still nothing to replay.
            reserved['next_live_at']=int(time.time())-1
            checkpoint.write_text(json.dumps(reserved))
            child=start();wait_for(state)
            assert json.loads(checkpoint.read_text())['next_live_at']>time.time()
            wait_for(lambda:state()['mode']=='broadcast_wait',seconds=25)
            assert len(get('/flights'))==boot_rows+1
            stop();before=len(calls)
            child=start();assert wait_for(state)['mode']=='broadcast_wait'
            time.sleep(2);assert len(calls)==before
            stop();child=None
            for invalid in ['{', json.dumps(dict(reserved,scenario_id='wrong'))]:
                checkpoint.write_text(invalid)
                bad=subprocess.run([str(root/'target/debug/shadow-tower')],cwd=root,env=env,capture_output=True,timeout=10)
                assert bad.returncode!=0
                assert len(calls)==before
            # Failure to reserve the first slot must fail before calling a model.
            checkpoint.unlink();(bootstrap/'broadcast-bootstrap.json.tmp').mkdir()
            bad=subprocess.run([str(root/'target/debug/shadow-tower')],cwd=root,env=env,capture_output=True,timeout=10)
            assert bad.returncode!=0 and len(calls)==before
            calls.clear();allow=True
            env['SHADOW_DATA_DIR']=tmp
            env['SHADOW_BROADCAST_LIVE_TIMEOUT_SECONDS']='300'
            child=start();initial=wait_for(state);assert initial['broadcast_program']['phase']=='live'
            replay=wait_for(lambda:(s if (s:=state())['mode']=='replay' else None),seconds=160)
            assert replay['broadcast_program']['phase']=='replay' and replay['broadcast_program']['recorded_at']
            assert len(calls)==11,len(calls)
            fid=replay['flight_id'];rows=len(get('/flights'))
            with urllib.request.urlopen(base) as r:assert 'id="broadcast-status"' in r.read().decode()
            try:
                urllib.request.urlopen(urllib.request.Request(base+'/control/reset',data=b''))
                raise AssertionError('public reset allowed')
            except urllib.error.HTTPError as e:assert e.code==403
            archive=data/'broadcast-session.json';saved=json.loads(archive.read_text())
            assert saved['recording']['frames'][-1]['departure_progress']['parked_tick'] is not None
            assert not (data/'session.json').exists()
            stop()
            # Shorten an otherwise real validated recording to exercise multiple
            # playback loops quickly. Keep the same flight and completed final frame.
            saved['recording']['frames']=[saved['recording']['frames'][0],saved['recording']['frames'][-1]]
            saved['next_live_at']=int(time.time())+3600
            archive.write_text(json.dumps(saved))
            child=start();resumed=wait_for(state)
            assert resumed['mode']=='replay' and resumed['flight_id']==fid
            generation=resumed['generation']
            wait_for(lambda:state()['generation']>=generation+2,seconds=15)
            assert len(calls)==11 and len(get('/flights'))==rows
            stop()
            # Force a near-future slot, then hold every controller request.
            saved['next_live_at']=int(time.time())+4
            archive.write_text(json.dumps(saved));allow=False
            env['SHADOW_BROADCAST_LIVE_TIMEOUT_SECONDS']='15'
            child=start();wait_for(state)
            fresh=wait_for(lambda:(s if (s:=state())['broadcast_program']['phase']=='live' else None),seconds=12)
            assert fresh['flight_id']!=fid
            fallback=wait_for(lambda:(s if (s:=state())['broadcast_program']['phase']=='replay' and s['broadcast_program']['last_error'] else None),seconds=25)
            assert 'timed out' in fallback['broadcast_program']['last_error']
            assert fallback['flight_id']==fid and len(get('/flights'))==rows+1
            after=json.loads(archive.read_text())
            assert after['recorded_at']==saved['recorded_at']
            assert after['recording']==saved['recording']
            before=len(calls);time.sleep(4);assert len(calls)==before
            stop();child=start();again=wait_for(state)
            assert again['mode']=='replay' and len(get('/flights'))==rows+1
            before=len(calls);time.sleep(3);assert len(calls)==before
            stop();child=None
            # Startup after a missed slot must persist its attempt before model
            # workers run, so a second restart does not launch another flight.
            after=json.loads(archive.read_text())
            after['next_live_at']=int(time.time())-1
            archive.write_text(json.dumps(after))
            child=start();due=wait_for(state)
            assert due['broadcast_program']['phase']=='live'
            assert json.loads(archive.read_text())['next_live_at']>time.time()
            rows_after_due=len(get('/flights'));assert rows_after_due==rows+2
            stop();child=start();resumed=wait_for(state)
            assert resumed['mode']=='replay' and len(get('/flights'))==rows_after_due
            before=len(calls);time.sleep(2);assert len(calls)==before
            stop();child=None
            # Invalid/partial caches must fail closed, not silently spend on a new run.
            after['recording']['frames']=after['recording']['frames'][:1]
            archive.write_text(json.dumps(after))
            bad=subprocess.run([str(root/'target/debug/shadow-tower')],cwd=root,env=env,capture_output=True,timeout=10)
            assert bad.returncode!=0 and b'completed parked flights' in bad.stderr
        finally:
            if child is not None and child.poll() is None:stop()
finally:
    model.shutdown();model.server_close();thread.join()
print('PASS: bootstrap interruption/timeout recovery, invalid/unwritable checkpoint rejection, live completion, repeated no-call replay, restart recovery, scheduled fresh flight, timeout fallback, immutable last-good recording, invalid-cache rejection')
