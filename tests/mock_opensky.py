"""Exercise live ingestion and rate limiting through a loopback-only OpenSky stub."""
import http.server
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import threading
import time
import urllib.request

class Handler(http.server.BaseHTTPRequestHandler):
    calls=0
    schedule_calls=0
    rate_limit=False
    def log_message(self,*_):pass
    def do_GET(self):
        if self.path.startswith('/schedule'):
            type(self).schedule_calls+=1
            assert self.headers.get('X-RapidAPI-Key')=='fixture-key'
            payload={'arrivals':[{'number':'AB123','callSign':'TEST123','status':'Expected','movement':{'airport':{'iata':'SEA'},'scheduledTime':{'local':'2026-11-18 12:00'}}}],'departures':[]}
            body=json.dumps(payload).encode();self.send_response(200);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(body)));self.end_headers();self.wfile.write(body);return
        type(self).calls+=1
        if self.rate_limit:
            self.send_response(429);self.send_header('X-Rate-Limit-Retry-After-Seconds','120');self.end_headers();return
        now=int(time.time())
        states=[['abc123',' TEST123 ','US',now,now,-122.6,45.6,None,False,None,None,None],['bad',None,'US',now,now,-122.6,45.6,None,False,None,None,None]]
        body=json.dumps({'time':now,'states':states}).encode();self.send_response(200);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(body)));self.end_headers();self.wfile.write(body)
def free_port():
    with socket.socket() as sock:sock.bind(('127.0.0.1',0));return sock.getsockname()[1]
def wait_for(fn):
    end=time.monotonic()+15
    while time.monotonic()<end:
        try:
            item=fn()
            if item:return item
        except (OSError,ValueError):pass
        time.sleep(.1)
    raise RuntimeError('timed out')
def main():
    root=Path(__file__).resolve().parents[1];stub=http.server.ThreadingHTTPServer(('127.0.0.1',0),Handler);thread=threading.Thread(target=stub.serve_forever,daemon=True);thread.start()
    with tempfile.TemporaryDirectory() as tmp:
        port=free_port();base=f'http://127.0.0.1:{port}';env=os.environ.copy()
        for key in ('SHADOW_LLM_ENDPOINT','SHADOW_LLM_MODEL','SHADOW_LLM_KEY','SHADOW_OPENSKY_CLIENT_ID','SHADOW_OPENSKY_CLIENT_SECRET'):env.pop(key,None)
        env.update({'SHADOW_TELEMETRY':'live','SHADOW_LISTEN':f'127.0.0.1:{port}','SHADOW_DATA_DIR':str(Path(tmp)/'data'),'SHADOW_OPENSKY_ENDPOINT':f'http://127.0.0.1:{stub.server_port}/states/all','SHADOW_POLL_SECONDS':'15','SHADOW_AERODATABOX_KEY':'fixture-key','SHADOW_SCHEDULE_ENDPOINT':f'http://127.0.0.1:{stub.server_port}/schedule'})
        proc=subprocess.Popen([str(root/'target/debug/shadow-tower')],cwd=root,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        def state():
            with urllib.request.urlopen(base+'/state',timeout=2) as response:return json.load(response)['snapshot']
        try:
            result=wait_for(lambda:(s if (s:=state())['aircraft'] else None)); assert result['mode']=='live';assert len(result['aircraft'])==1
            obs=result['aircraft'][0]['observation'];assert obs['source']=='opensky' and obs['callsign']=='TEST123' and obs['altitude_m'] is None and obs['heading_deg'] is None
            assert result['aircraft'][0]['inferred_phase']=='airborne / unknown'
            result=wait_for(lambda:(s if (s:=state())['aircraft'] and s['aircraft'][0]['schedule_match'] else None))
            assert result['aircraft'][0]['schedule_match']['number']=='AB123' and result['aircraft'][0]['schedule_match']['other_airport']=='SEA'
            assert result['schedule']['status'].startswith('AeroDataBox') and 'fixture-key' not in json.dumps(result)
            assert not result['transmissions'];assert Handler.calls==1 and Handler.schedule_calls==1
            print('PASS: mock OpenSky and schedule ingestion preserves missing fields and joins only the exact callsign')
        finally:proc.terminate();proc.wait(timeout=5)
    stub.shutdown();stub.server_close();thread.join()
if __name__=='__main__':main()
