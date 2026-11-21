"""Verify an altitude instruction applies to its selected simulated flight only."""
import http.server
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import urllib.request
from mock_session import free_port, wait_for

class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_): pass
    def do_POST(self):
        request=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        pilot='fictional pilot' in request['messages'][0]['content']
        context=json.loads(request['messages'][1]['content'])
        if not pilot and len(context['traffic'])<2:
            answer={'speak':False,'callsign':'','text':'','heading':None,'altitude_ft':None}
        else:
            answer={'speak':True,'callsign':'COLUMBIA42','text':'COLUMBIA42, descend and maintain 4000 feet'}
            if not pilot: answer['altitude_ft']=4000
        data=json.dumps({'choices':[{'message':{'content':json.dumps(answer)}}]}).encode()
        self.send_response(200);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(data)));self.end_headers();self.wfile.write(data)

root=Path(__file__).resolve().parents[1]
server=http.server.ThreadingHTTPServer(('127.0.0.1',0),Handler)
thread=threading.Thread(target=server.serve_forever,daemon=True);thread.start()
with tempfile.TemporaryDirectory() as tmp:
    port=free_port();base=f'http://127.0.0.1:{port}'
    env=os.environ.copy();env.update({'SHADOW_TELEMETRY':'simulation','SHADOW_LISTEN':f'127.0.0.1:{port}','SHADOW_DATA_DIR':tmp,'SHADOW_SIM_WINDOW_SECONDS':'20','SHADOW_SIM_SPAWN_SECONDS':'2','SHADOW_ASSESS_SECONDS':'1','SHADOW_RADIO_INTERVAL_SECONDS':'0','SHADOW_TTS_PROVIDER':'none','SHADOW_LLM_ENDPOINT':f'http://127.0.0.1:{server.server_port}/chat','SHADOW_LLM_MODEL':'mock'})
    child=subprocess.Popen([str(root/'target/debug/shadow-tower')],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    def get(path):
        with urllib.request.urlopen(base+path,timeout=2) as r:return json.load(r)
    def selected():
        state=get('/state')['snapshot']
        return state if any(a['observation']['callsign']=='COLUMBIA42' and a['assigned_altitude_ft']==4000 for a in state['aircraft']) else None
    try:
        state=wait_for(selected,seconds=20)
        aircraft={a['observation']['callsign']:a for a in state['aircraft']}
        assert aircraft['CASCADE21']['assigned_altitude_ft'] is None
        assert aircraft['COLUMBIA42']['assigned_altitude_ft']==4000
        def descended():
            a=next(a for a in get('/state')['snapshot']['aircraft'] if a['observation']['callsign']=='COLUMBIA42')
            return a if a['observation']['altitude_m']<1799 else None
        assert wait_for(descended,seconds=5)['observation']['vertical_rate_ms']<0
        events=get('/flights/'+aircraft['COLUMBIA42']['flight_id']+'/events')
        assert any(e['kind']=='altitude_assigned' and e['details']['altitude_ft']==4000 for e in events)
        flights=get('/flights'); assert next(f for f in flights if f['id']==aircraft['COLUMBIA42']['flight_id'])['assigned_altitude_ft']==4000
        print('PASS: selected flight descends and stores altitude; other flight remains unchanged')
    finally:
        child.terminate()
        try: child.wait(timeout=5)
        except subprocess.TimeoutExpired: child.kill();child.wait()
server.shutdown();server.server_close();thread.join()
