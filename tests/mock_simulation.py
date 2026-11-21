"""Exercise controller -> pilot -> gradual simulated movement with a local model."""
import http.server
import json
import os
import sqlite3
from pathlib import Path
import subprocess
import tempfile
import threading
import time
import urllib.request
from mock_session import free_port, wait_for

class Handler(http.server.BaseHTTPRequestHandler):
    heading = 300
    def log_message(self, *_): pass
    def do_POST(self):
        request=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        prompt=request['messages'][0]['content']
        context=json.loads(request['messages'][1]['content'])
        pilot='fictional pilot' in prompt
        call=(context['aircraft'] if pilot else context['traffic'][0])['observation']['callsign']
        answer={'speak':True,'callsign':call,'text':f'{call}, heading {self.heading}' if not pilot else f'{call}, heading {self.heading}, roger.'}
        if not pilot: answer['heading']=self.heading
        data=json.dumps({'choices':[{'message':{'content':json.dumps(answer)}}]}).encode()
        self.send_response(200); self.send_header('Content-Type','application/json'); self.send_header('Content-Length',str(len(data))); self.end_headers(); self.wfile.write(data)

def run_case(heading):
    Handler.heading=heading
    model=http.server.ThreadingHTTPServer(('127.0.0.1',0),Handler)
    thread=threading.Thread(target=model.serve_forever,daemon=True);thread.start()
    root=Path(__file__).resolve().parents[1]
    with tempfile.TemporaryDirectory() as tmp:
        port=free_port(); base=f'http://127.0.0.1:{port}'
        env=os.environ.copy();env.update({'SHADOW_TELEMETRY':'simulation','SHADOW_LISTEN':f'127.0.0.1:{port}', 'SHADOW_DATA_DIR':tmp, 'SHADOW_LLM_ENDPOINT':f'http://127.0.0.1:{model.server_port}/chat', 'SHADOW_LLM_MODEL':'mock', 'SHADOW_TTS_PROVIDER':'none'})
        child=subprocess.Popen([str(root/'target/debug/shadow-tower')],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        def state():
            with urllib.request.urlopen(base+'/state',timeout=2) as r:return json.load(r)['snapshot']
        try:
            if heading == 300:
                s=wait_for(lambda:(v if (v:=state())['aircraft'] and v['aircraft'][0]['assigned_heading_deg']==300 else None))
                assert [x['speaker'] for x in s['transmissions'][:2]]==['controller','pilot']
                first=s['aircraft'][0]['observation']['heading_deg']; assert first < 300
                s=wait_for(lambda:(v if (v:=state())['aircraft'][0]['observation']['heading_deg']>first else None))
                assert s['aircraft'][0]['observation']['heading_deg'] < 300
                flight_id=s['flight_id']; assert flight_id
                with urllib.request.urlopen(base+'/flights') as r: flights=json.load(r)
                assert flights[0]['id']==flight_id and flights[0]['assigned_heading_deg']==300
                with urllib.request.urlopen(base+'/flights/'+flight_id+'/events') as r: events=json.load(r)
                assert [e['kind'] for e in events]==['flight_created','radio_transmission','radio_transmission','heading_assigned']
                assert [e['details'].get('speaker') for e in events[1:3]]==['controller','pilot']
            else:
                s=wait_for(lambda:(v if 'unavailable' in (v:=state())['status'].lower() else None))
                assert s['aircraft'][0]['assigned_heading_deg'] is None and not s['transmissions']
        finally:
            child.terminate()
            try: child.wait(timeout=5)
            except subprocess.TimeoutExpired: child.kill();child.wait()
        if heading == 300:
            with sqlite3.connect(Path(tmp)/'flights.sqlite3') as db:
                assert db.execute('select assigned_heading from flights where id=?',(flight_id,)).fetchone()==(300,)
                assert db.execute('select count(*) from flight_events where flight_id=?',(flight_id,)).fetchone()==(4,)
    model.shutdown(); model.server_close();thread.join()

if __name__=='__main__':
    run_case(300);run_case(999)
    print('PASS: pilot acknowledgement precedes gradual turn; invalid heading is rejected')
