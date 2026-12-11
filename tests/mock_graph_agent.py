"""Run the mapped graph benchmark through a fake HTTP model. No credentials needed.
Usage: python3 tests/mock_graph_agent.py EXPORTED_SCENARIO.json
"""
import http.server
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading

root=Path(__file__).resolve().parents[1]
requests=[]
class Provider(http.server.BaseHTTPRequestHandler):
    def log_message(self,*args):pass
    def do_POST(self):
        payload=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        assert self.headers['Authorization']=='Bearer offline-test'
        assert 'operational route graph' in payload['messages'][0]['content']
        observation=json.loads(payload['messages'][1]['content'])
        assert observation['schema']=='airport_graph_v4'
        assert len(payload['messages'][1]['content'].encode())<=65536
        assert 'state' not in observation
        selected=[];movements=set()
        for index,check in enumerate(observation['clearance_checks']):
            if not check['allowed']:continue
            conflicts=set()
            for source, relations in observation['airport_graph']['relationships'].items():
                for relation in relations:
                    if relation['kind'] not in {'shared_ground','shared_runway','shared_stand'}:continue
                    target=relation['other_movement']
                    if source==check['movement_id']:conflicts.add(target)
                    if target==check['movement_id']:conflicts.add(source)
            if movements & conflicts:continue
            selected.append(index);movements.add(check['movement_id'])
        assert selected, 'model called with no available request'
        requests.append(payload)
        reply=json.dumps({'order':selected,'reason':'Offline graph-aware greedy policy'})
        body=json.dumps({'usage':{'total_tokens':1},'choices':[{'finish_reason':'stop','message':{'content':reply}}]}).encode()
        self.send_response(200);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(body)));self.end_headers();self.wfile.write(body)

server=http.server.ThreadingHTTPServer(('127.0.0.1',0),Provider)
threading.Thread(target=server.serve_forever,daemon=True).start()
try:
    with tempfile.TemporaryDirectory(prefix='shadow-graph-mock-') as directory:
        output=Path(directory)/'run.json'
        env=dict(os.environ,SHADOW_LLM_ENDPOINT=f'http://127.0.0.1:{server.server_port}/chat/completions',SHADOW_LLM_MODEL='offline-test',SHADOW_LLM_KEY='offline-test')
        command=[str(root/'target/release/examples/airport_agent'),'--scenario',str(Path(sys.argv[1]).resolve()),'--until','10000','--max-calls','24','--output',str(output)]
        subprocess.run(command,cwd=root,env=env,check=True)
        artifact=json.loads(output.read_text());benchmark=artifact['benchmark']
        assert benchmark['version']==3
        assert benchmark['agent']==benchmark['resource_aware_baseline']
        assert benchmark['agent']['final_tick']==1931
        assert len(requests)==len(benchmark['exchanges'])==9
        assert all(r['messages'][0]['content']==benchmark['instruction'] for r in requests)
        before=output.read_bytes(),len(requests)
        result=subprocess.run(command,cwd=root,env=env,capture_output=True)
        assert result.returncode!=0 and before==(output.read_bytes(),len(requests))
        print('Graph HTTP adapter, prompt/audit agreement, 9-call PDX completion, baseline parity and overwrite protection passed.')
finally:
    server.shutdown();server.server_close()
