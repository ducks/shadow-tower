"""Local end-to-end fixture: scripted HTTP model and fake TTS, no paid calls."""
import http.server
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.request

requests = []
class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_): pass
    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        requests.append(request)
        prompt = request['messages'][0]['content']
        context = json.loads(request['messages'][1]['content'])
        pilot = 'fictional pilot' in prompt
        call = (context['aircraft'] if pilot else context['traffic'][-1])['observation']['callsign']
        text = f'{call}, simulated pilot acknowledgement.' if pilot else f'{call}, simulated controller transmission.'
        answer = {'speak': True, 'callsign': call, 'text': text}
        body = json.dumps({'choices':[{'message':{'content':json.dumps(answer)}}]}).encode()
        self.send_response(200); self.send_header('Content-Type','application/json'); self.send_header('Content-Length',str(len(body))); self.end_headers(); self.wfile.write(body)

def free_port():
    with socket.socket() as s:
        s.bind(('127.0.0.1', 0)); return s.getsockname()[1]

def wait_for(fn, seconds=30):
    end=time.monotonic()+seconds
    while time.monotonic()<end:
        try:
            result=fn()
            if result: return result
        except (OSError, ValueError, urllib.error.URLError): pass
        time.sleep(.15)
    raise RuntimeError('timed out waiting for fixture')

def main():
    root=Path(__file__).resolve().parents[1]
    model=http.server.ThreadingHTTPServer(('127.0.0.1',0),Handler)
    thread=threading.Thread(target=model.serve_forever,daemon=True);thread.start()
    with tempfile.TemporaryDirectory() as tmp:
        temp=Path(tmp); fake=temp/'fake-piper'; log=temp/'voices.log'
        fake.write_text('''#!/usr/bin/env python3
import os,sys,wave
args=sys.argv
with open(os.environ["SHADOW_TEST_VOICES"],"a") as f:f.write(args[args.index("--model")+1]+"\\n")
sys.stdin.read()
with wave.open(args[args.index("--output_file")+1],"wb") as w:
 w.setnchannels(1);w.setsampwidth(2);w.setframerate(8000);w.writeframes(b"\\0\\0"*800)
''');fake.chmod(0o755)
        port=free_port(); base=f'http://127.0.0.1:{port}'
        env=os.environ.copy();env.update({'SHADOW_TELEMETRY':'synthetic','SHADOW_LISTEN':f'127.0.0.1:{port}','SHADOW_DATA_DIR':str(temp/'data'), 'SHADOW_LLM_ENDPOINT':f'http://127.0.0.1:{model.server_port}/v1/chat/completions','SHADOW_LLM_MODEL':'scripted-test','SHADOW_PIPER_BIN':str(fake),'SHADOW_PIPER_CONTROLLER_MODEL':'controller.onnx','SHADOW_PIPER_PILOT_MODEL':'pilot.onnx','SHADOW_TEST_VOICES':str(log)})
        real_piper = os.environ.get('SHADOW_TEST_REAL_PIPER')
        if real_piper:
            env['SHADOW_PIPER_BIN'] = real_piper
            env['SHADOW_PIPER_CONTROLLER_MODEL'] = os.environ['SHADOW_TEST_REAL_VOICE']
            env['SHADOW_PIPER_PILOT_MODEL'] = os.environ['SHADOW_TEST_REAL_VOICE']
        child=subprocess.Popen([str(root/'target/debug/shadow-tower')],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE)
        def get(path):
            with urllib.request.urlopen(base+path, timeout=2) as r:return r.read()
        def post(path):
            with urllib.request.urlopen(urllib.request.Request(base+path,data=b'',method='POST'),timeout=5) as r:return r.status
        try:
            state=wait_for(lambda:json.loads(get('/state')))
            assert state['airport']['icao']=='KPDX' and len(state['airport']['runways'])==3
            state=wait_for(lambda:(s if len((s:=json.loads(get('/state')))['snapshot']['transmissions'])>=2 else None), seconds=120 if real_piper else 30)
            tx=state['snapshot']['transmissions']; assert tx[0]['speaker']=='controller' and tx[1]['speaker']=='pilot'
            assert tx[0]['callsign']==tx[1]['callsign'] and all(x['audio_status']=='ready' for x in tx[:2])
            assert get(tx[0]['audio_url']).startswith(b'RIFF')
            if not real_piper: assert log.read_text().splitlines()[:2]==['controller.onnx','pilot.onnx']
            context=json.loads(requests[0]['messages'][1]['content']); assert len(context['traffic'])==3
            assert context['aircraft'] is None and tx[0]['callsign']==context['traffic'][-1]['observation']['callsign']
            time.sleep(1.3); assert post('/control/pause')==204; paused=json.loads(get('/state'))['snapshot']['tick']; time.sleep(1.2); assert json.loads(get('/state'))['snapshot']['tick']==paused
            assert post('/control/save')==204; recording=json.loads((temp/'data/session.json').read_text()); assert any(len(frame['transmissions'])>=2 for frame in recording['frames'])
            before=len(requests); assert post('/control/replay')==204; time.sleep(2.5); assert len(requests)==before
            assert json.loads(get('/state'))['snapshot']['mode']=='replay'
            assert post('/control/imagine')==204
            state=wait_for(lambda:(s if len((s:=json.loads(get('/state')))['snapshot']['transmissions'])>=2 else None), seconds=120 if real_piper else 30)
            assert state['snapshot']['mode']=='replay_ai' and len(requests)>before
            recorded=recording['frames'][min(state['snapshot']['tick'],len(recording['frames'])-1)]
            assert state['snapshot']['aircraft']==recorded['aircraft']
            assert post('/control/save')==204
            assert (temp/'data/derived-session.json').exists()
            assert json.loads((temp/'data/session.json').read_text())==recording
            print('PASS: synthetic radar, mock model controller and pilot, ' + ('real Piper' if real_piper else 'mock speech') + ', pause, save, and offline replay')
        finally:
            child.terminate()
            try: child.wait(timeout=5)
            except subprocess.TimeoutExpired: child.kill();child.wait()
    model.shutdown();model.server_close();thread.join()
if __name__=='__main__':main()
