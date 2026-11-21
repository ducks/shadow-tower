"""End-to-end cockpit line, audio file, channel isolation, and offline replay."""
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

root=Path(__file__).resolve().parents[1]
Handler.acknowledge=True; Handler.requests=[]
server=http.server.ThreadingHTTPServer(('127.0.0.1',0),Handler)
thread=threading.Thread(target=server.serve_forever,daemon=True);thread.start()
with tempfile.TemporaryDirectory() as tmp:
    temp=Path(tmp); piper=temp/'piper'
    piper.write_text('''#!/usr/bin/env python3
import sys,wave
sys.stdin.read()
with wave.open(sys.argv[sys.argv.index("--output_file")+1],"wb") as w:
 w.setnchannels(1);w.setsampwidth(2);w.setframerate(8000);w.writeframes(b"\\0\\0"*800)
''');piper.chmod(0o755)
    port=free_port();base=f'http://127.0.0.1:{port}'
    env=os.environ.copy();env.update({'SHADOW_TELEMETRY':'departure','SHADOW_LISTEN':f'127.0.0.1:{port}',
        'SHADOW_DATA_DIR':str(temp/'data'),'SHADOW_DEPARTURE_STEP_SECONDS':'15','SHADOW_ASSESS_SECONDS':'30',
        'SHADOW_TTS_PROVIDER':'piper','SHADOW_PIPER_BIN':str(piper),'SHADOW_PIPER_CONTROLLER_MODEL':'controller.onnx','SHADOW_PIPER_PILOT_MODEL':'pilot.onnx',
        'SHADOW_LLM_ENDPOINT':f'http://127.0.0.1:{server.server_port}/chat','SHADOW_LLM_MODEL':'mock'})
    child=subprocess.Popen([str(root/'target/debug/shadow-tower')],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    def get(path):
        with urllib.request.urlopen(base+path,timeout=2) as r:return r.read()
    def state():return json.loads(get('/state'))['snapshot']
    def post(path):
        with urllib.request.urlopen(urllib.request.Request(base+path,data=b'',method='POST'),timeout=5) as r:return r.status
    try:
        s=wait_for(lambda:(s if (s:=state())['cockpit_transmissions'] else None),seconds=25)
        line=s['cockpit_transmissions'][0]; assert line['audio_status']=='ready'
        assert line['text']=='Positive rate.' and get(line['audio_url']).startswith(b'RIFF')
        assert not any(t['text']==line['text'] for t in s['transmissions'])
        events=json.loads(get('/flights/'+line['flight_id']+'/events'))
        assert any(e['kind']=='cockpit_transmission' and e['details']['id']==line['id'] for e in events)
        time.sleep(1.3);assert post('/control/pause')==204;assert post('/control/save')==204
        recording=json.loads((temp/'data/session.json').read_text())
        assert any(any(t['id']==line['id'] for t in f['cockpit_transmissions']) for f in recording['frames'])
        before=len(Handler.requests);assert post('/control/replay')==204;time.sleep(2.5)
        assert len(Handler.requests)==before
        print('PASS: cockpit audio, flight history, channel isolation, recorded replay without model calls')
    finally:
        child.terminate()
        try:child.wait(timeout=5)
        except subprocess.TimeoutExpired:child.kill();child.wait()
server.shutdown();server.server_close();thread.join()
