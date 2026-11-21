"""Controller chooses the second of two flights; only that flight turns."""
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
        data=json.loads(request['messages'][1]['content'])
        if not pilot and len(data['traffic'])<2:
            answer={'speak':False,'callsign':'','text':'','heading':None}
        else:
            call=data['aircraft']['observation']['callsign'] if pilot else 'COLUMBIA42'
            answer={'speak':True,'callsign':call,'text':f'{call}, heading 300'}
            if not pilot: answer['heading']=300
        output=json.dumps({'choices':[{'message':{'content':json.dumps(answer)}}]}).encode()
        self.send_response(200);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(output)));self.end_headers();self.wfile.write(output)

root=Path(__file__).resolve().parents[1]
server=http.server.ThreadingHTTPServer(('127.0.0.1',0),Handler)
thread=threading.Thread(target=server.serve_forever,daemon=True);thread.start()
with tempfile.TemporaryDirectory() as tmp:
    port=free_port();base=f'http://127.0.0.1:{port}'
    env=os.environ.copy();env.update({'SHADOW_TELEMETRY':'simulation','SHADOW_LISTEN':f'127.0.0.1:{port}',
        'SHADOW_DATA_DIR':tmp,'SHADOW_SIM_WINDOW_SECONDS':'20','SHADOW_SIM_SPAWN_SECONDS':'2',
        'SHADOW_ASSESS_SECONDS':'1','SHADOW_RADIO_INTERVAL_SECONDS':'0','SHADOW_TTS_PROVIDER':'none',
        'SHADOW_LLM_ENDPOINT':f'http://127.0.0.1:{server.server_port}/chat','SHADOW_LLM_MODEL':'mock'})
    child=subprocess.Popen([str(root/'target/debug/shadow-tower')],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    def get(path):
        with urllib.request.urlopen(base+path,timeout=2) as r:return json.load(r)
    try:
        def selected():
            s=get('/state')['snapshot']
            return s if any(a['observation']['callsign']=='COLUMBIA42' and a['assigned_heading_deg']==300 for a in s['aircraft']) else None
        state=wait_for(selected,seconds=20)
        aircraft={a['observation']['callsign']:a for a in state['aircraft']}
        assert aircraft['CASCADE21']['assigned_heading_deg'] is None
        assert aircraft['COLUMBIA42']['assigned_heading_deg']==300
        assert aircraft['CASCADE21']['flight_id']!=aircraft['COLUMBIA42']['flight_id']
        first=get('/flights/'+aircraft['CASCADE21']['flight_id']+'/events')
        second=get('/flights/'+aircraft['COLUMBIA42']['flight_id']+'/events')
        assert all(e['kind']!='heading_assigned' for e in first)
        assert any(e['kind']=='heading_assigned' for e in second)
        print('PASS: selected flight turns, other flight and history remain unchanged')
    finally:
        child.terminate()
        try:child.wait(timeout=5)
        except subprocess.TimeoutExpired:child.kill();child.wait()
server.shutdown();server.server_close();thread.join()
