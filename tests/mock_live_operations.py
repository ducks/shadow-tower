"""Live map lifecycle test with a local provider; no paid calls.
Build shadow-tower and airport_schedule first.
"""
import argparse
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
parser=argparse.ArgumentParser()
parser.add_argument('--rolling',action='store_true')
parser.add_argument('--scripted',action='store_true')
parser.add_argument('--mode',choices=['normal','http_error','invalid','budget','storage_error','late_storage_error'])
parser.add_argument('--profile',default='debug',choices=['debug','release'])
args=parser.parse_args()
BIN=ROOT/'target'/args.profile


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
            entered.set();assert gate.wait(30)
            if args.rolling:
                assert observation['schema']=='airport_graph_v4'
                assert observation['taxi_following']['gap_m']==15
                assert 'rolling braking' in payload['messages'][0]['content']
                assert observation['action_definitions']
            if mode=='late_storage_error' and len(calls)==2:
                gate.clear();assert gate.wait(30)
            if mode=='http_error':
                self.send_response(503);self.end_headers();return
            reply={'order':list(range(len(observation['pending_requests']))),'reason':'offline controller'}
            if args.rolling:
                reply['order']=next(([i] for i,c in enumerate(observation['clearance_checks']) if c['allowed'] and c['permission']!='hold'),[])
            if mode=='invalid':reply['order']=[999]
            body=json.dumps({'choices':[{'finish_reason':'stop','message':{'content':json.dumps(reply)}}]}).encode()
            self.send_response(200);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(body)));self.end_headers();self.wfile.write(body)
    provider=http.server.ThreadingHTTPServer(('127.0.0.1',0),Provider)
    threading.Thread(target=provider.serve_forever,daemon=True).start()
    port=free_port();url=f'http://127.0.0.1:{port}';directory=root/mode
    config=json.loads((ROOT/('config/kpdx-following-arrivals.json' if args.rolling else 'config/kpdx-multi-flight.json')).read_text())
    config.update(seconds_per_frame=15,frame_ms=50)
    for stand in config['stands'].values():
        for key in stand:stand[key]=str(ROOT/'config'/stand[key])
    for flight in config['flights']:
        if 'arrival_profile' in flight:flight['arrival_profile']=str(ROOT/'config'/flight['arrival_profile'])
    if 'procedures' in config:config['procedures']=str(ROOT/'config'/config['procedures'])
    config_path=root/(mode+'.json');config_path.write_text(json.dumps(config))
    env={k:v for k,v in os.environ.items() if k not in ['SHADOW_MAP_JOURNAL','SHADOW_MAP_EXPORT','SHADOW_SCENARIO']}
    env.update(SHADOW_TELEMETRY='operations-live',SHADOW_LISTEN=f'127.0.0.1:{port}',SHADOW_MAP_CONFIG=str(config_path),SHADOW_MAP_RUN_DIR=str(directory),SHADOW_MAP_MAX_CALLS='1' if mode=='budget' else '80',SHADOW_LLM_ENDPOINT=f'http://127.0.0.1:{provider.server_port}/completion',SHADOW_LLM_MODEL='offline',SHADOW_LLM_KEY='offline-only')
    env['SHADOW_MAP_CONTROLLER']='scripted' if args.scripted else 'model'
    with (root/(mode+'.log')).open('w') as log:
        process=subprocess.Popen([str(BIN/'shadow-tower')],env=env,cwd=ROOT,stdout=log,stderr=log)
        try:
            if not args.scripted:
                assert entered.wait(45),'provider never called: '+(root/(mode+'.log')).read_text()
            else:
                deadline=time.monotonic()+45
                while time.monotonic()<deadline:
                    try:get(url+'/state');break
                    except (OSError,urllib.error.URLError):time.sleep(.1)
            first=get(url+'/state')['snapshot']
            if not args.scripted:
                assert first['map_live']['phase']=='awaiting_model'
                for _ in range(4):
                    assert get(url+'/state')['snapshot']['tick']==first['tick']
                assert len(calls)==1,'viewers triggered model calls'
                assert get(url+'/state?tick=9999')['snapshot']['tick']==first['tick'],'viewer sought live clock'
            try:urllib.request.urlopen(urllib.request.Request(url+'/control/reset',method='POST'))
            except urllib.error.HTTPError as error:assert error.code==404
            else:raise AssertionError('live reset route exists')
            if mode=='storage_error':
                (directory/'progress.jsonl').unlink();(directory/'progress.jsonl').mkdir()
            gate.set()
            if mode=='late_storage_error':
                deadline=time.monotonic()+60
                while len(calls)<2 and time.monotonic()<deadline:time.sleep(.02)
                assert len(calls)==2
                time.sleep(.1)
                first=get(url+'/state')['snapshot']
                assert first['tick']>0
                # Preserve persisted evidence, but fail the next append.
                (directory/'progress.jsonl').rename(directory/'saved-progress.jsonl')
                (directory/'progress.jsonl').mkdir()
                gate.set()
            deadline=time.monotonic()+180
            while time.monotonic()<deadline:
                state=get(url+'/state')['snapshot']
                if state['map_live']['phase'] in ['complete','provider_error','invalid_reply','call_limit','storage_error']:break
                time.sleep(.1)
            expected={'normal':'complete','http_error':'provider_error','invalid':'invalid_reply','budget':'call_limit','storage_error':'storage_error','late_storage_error':'storage_error'}[mode]
            assert state['map_live']['phase']==expected,state['map_live']
            journal=get(url+'/operations/journal')
            if mode in ('storage_error','late_storage_error'):
                assert len(calls)==(1 if mode=='storage_error' else 2)
                assert state['tick']==first['tick']
                if mode=='storage_error':
                    assert all(a['outcome']!='accepted' or a['record']['action']['kind']!='clear' for a in journal['attempts'])
                else:
                    (directory/'progress.jsonl').rmdir()
                    (directory/'saved-progress.jsonl').rename(directory/'progress.jsonl')
                    exported=root/(mode+'-recovered.json')
                    subprocess.run(['python3',str(ROOT/'tools/recover_live_operations.py'),str(directory),str(exported)],check=True)
                    assert json.loads(exported.read_text())==journal
                    replay=subprocess.run([str(BIN/'examples/airport_schedule'),'--replay',str(exported)],cwd=ROOT,capture_output=True)
                    assert replay.returncode==1 and b'Final tick:' in replay.stdout,replay.stdout+replay.stderr
            else:
                artifact=json.loads((directory/'checkpoint.json').read_text())
                assert artifact['benchmark']['agent_journal']==journal
                assert artifact['benchmark']['agent']['complete']==(mode=='normal')
                if args.rolling and mode=='normal':
                    assert artifact['benchmark']['agent']['departed_flights']==6
                    assert artifact['benchmark']['agent']['parked_flights']==2
                    assert len([f for f in state['traffic'] if f['phase']=='parked'])==2
                if args.scripted:
                    assert not calls and not artifact['provider']['responses']
                # The incremental stream reconstructs exactly the final journal.
                batches=[json.loads(line) for line in (directory/'progress.jsonl').read_text().splitlines()]
                assert [a for batch in batches for a in batch['attempts']]==journal['attempts']
                assert [b['sequence'] for b in batches]==list(range(len(batches)))
                exported=root/(mode+'-journal.json');exported.write_text(json.dumps(journal))
                replay=subprocess.run([str(BIN/'examples/airport_schedule'),'--replay',str(exported)],cwd=ROOT,capture_output=True)
                assert replay.returncode==(0 if mode=='normal' else 1)
            assert not state['playing']
            before=len(calls);time.sleep(.3);assert len(calls)==before
            print(mode,'passed;',len(calls),'calls;',state['tick'],'ticks',flush=True)
        finally:
            gate.set();process.terminate();process.wait(timeout=5);provider.shutdown();provider.server_close()
    # Existing output directories must refuse startup before calling a provider.
    refused=subprocess.run([str(BIN/'shadow-tower')],env=env,cwd=ROOT,capture_output=True,timeout=5)
    assert refused.returncode!=0

with tempfile.TemporaryDirectory() as temporary:
    root=Path(temporary)
    for mode in ([args.mode] if args.mode else ['normal','http_error','invalid','budget','storage_error']):run_case(root,mode)
