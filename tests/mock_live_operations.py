"""Live map lifecycle test with a local provider; no paid calls.
Build shadow-tower and airport_schedule first.
"""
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

ROOT=Path(__file__).resolve().parents[1]

def free_port():
    with socket.socket() as sock:
        sock.bind(('127.0.0.1',0))
        return sock.getsockname()[1]

def get(url):
    with urllib.request.urlopen(url,timeout=3) as response:return json.load(response)

def run_case(root,mode):
    gate=threading.Event();entered=threading.Event();calls=[]
    class Provider(http.server.BaseHTTPRequestHandler):
        def log_message(self,*args):pass
        def do_POST(self):
            payload=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            assert self.headers['Authorization']=='Bearer offline-only'
            observation=json.loads(payload['messages'][1]['content']);calls.append(observation)
            entered.set();assert gate.wait(20)
            if mode=='http_error':
                self.send_response(503);self.end_headers();return
            reply={'order':list(range(len(observation['pending_requests']))),'reason':'offline controller'}
            if mode=='invalid':reply['order']=[999]
            body=json.dumps({'choices':[{'finish_reason':'stop','message':{'content':json.dumps(reply)}}]}).encode()
            self.send_response(200);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(body)));self.end_headers();self.wfile.write(body)
    provider=http.server.ThreadingHTTPServer(('127.0.0.1',0),Provider)
    threading.Thread(target=provider.serve_forever,daemon=True).start()
    port=free_port();url=f'http://127.0.0.1:{port}';directory=root/mode
    config=json.loads((ROOT/'config/kpdx-multi-flight.json').read_text())
    config.update(seconds_per_frame=15,frame_ms=50)
    for stand in config['stands'].values():
        for key in stand:stand[key]=str(ROOT/'config'/stand[key])
    config_path=root/(mode+'.json');config_path.write_text(json.dumps(config))
    env={k:v for k,v in os.environ.items() if k not in ['SHADOW_MAP_JOURNAL','SHADOW_MAP_EXPORT','SHADOW_SCENARIO']}
    env.update(SHADOW_TELEMETRY='operations-live',SHADOW_LISTEN=f'127.0.0.1:{port}',SHADOW_MAP_CONFIG=str(config_path),SHADOW_MAP_RUN_DIR=str(directory),SHADOW_MAP_MAX_CALLS='1' if mode=='budget' else '24',SHADOW_LLM_ENDPOINT=f'http://127.0.0.1:{provider.server_port}/completion',SHADOW_LLM_MODEL='offline',SHADOW_LLM_KEY='offline-only')
    with (root/(mode+'.log')).open('w') as log:
        process=subprocess.Popen([str(ROOT/'target/debug/shadow-tower')],env=env,cwd=ROOT,stdout=log,stderr=log)
        try:
            assert entered.wait(15),'provider never called'
            first=get(url+'/state')['snapshot'];assert first['map_live']['phase']=='awaiting_model'
            for _ in range(4):
                assert get(url+'/state')['snapshot']['tick']==first['tick']
            assert len(calls)==1,'viewers triggered model calls'
            assert get(url+'/state?tick=9999')['snapshot']['tick']==first['tick'],'viewer sought live clock'
            try:urllib.request.urlopen(urllib.request.Request(url+'/control/reset',method='POST'))
            except urllib.error.HTTPError as error:assert error.code==404
            else:raise AssertionError('live reset route exists')
            if mode=='storage_error':(directory/'checkpoint.tmp').write_text('block checkpoint commit')
            gate.set();deadline=time.monotonic()+90
            while time.monotonic()<deadline:
                state=get(url+'/state')['snapshot']
                if state['map_live']['phase'] in ['complete','provider_error','invalid_reply','call_limit','storage_error']:break
                time.sleep(.1)
            expected={'normal':'complete','http_error':'provider_error','invalid':'invalid_reply','budget':'call_limit','storage_error':'storage_error'}[mode]
            assert state['map_live']['phase']==expected,state['map_live']
            journal=get(url+'/operations/journal')
            if mode=='storage_error':
                assert len(calls)==1
                assert all(a['outcome']!='accepted' or a['record']['action']['kind']!='clear' for a in journal['attempts'])
                assert state['tick']==0
            else:
                artifact=json.loads((directory/'checkpoint.json').read_text())
                assert artifact['benchmark']['agent_journal']==journal
                assert artifact['benchmark']['agent']['complete']==(mode=='normal')
                exported=root/(mode+'-journal.json');exported.write_text(json.dumps(journal))
                replay=subprocess.run([str(ROOT/'target/debug/examples/airport_schedule'),'--replay',str(exported)],cwd=ROOT,capture_output=True)
                assert replay.returncode==(0 if mode=='normal' else 1)
            assert not state['playing']
            before=len(calls);time.sleep(.3);assert len(calls)==before
            print(mode,'passed;',len(calls),'calls;',state['tick'],'ticks',flush=True)
        finally:
            gate.set();process.terminate();process.wait(timeout=5);provider.shutdown();provider.server_close()
    # Existing output directories must refuse startup before calling a provider.
    refused=subprocess.run([str(ROOT/'target/debug/shadow-tower')],env=env,cwd=ROOT,capture_output=True,timeout=5)
    assert refused.returncode!=0

with tempfile.TemporaryDirectory() as temporary:
    root=Path(temporary)
    for mode in ['normal','http_error','invalid','budget','storage_error']:run_case(root,mode)
