"""Exercise hosted speech over loopback; no external API calls or credentials."""
import http.server
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import urllib.request
from mock_session import Handler as ModelHandler, free_port, wait_for

calls = []
class SpeechHandler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_): pass
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        calls.append((self.headers.get('Authorization'), body))
        # Test both successful audio and a JSON error masquerading as HTTP 200.
        if body['voice'] == 'controller-voice':
            data, content_type = b'ID3' + bytes(100), 'audio/mpeg'
        else:
            data, content_type = b'{"error":"unavailable"}', 'application/json'
        self.send_response(200)
        self.send_header('Content-Type', content_type)
        self.send_header('Content-Length', str(len(data)))
        self.end_headers()
        self.wfile.write(data)

def main():
    root = Path(__file__).resolve().parents[1]
    model = http.server.ThreadingHTTPServer(('127.0.0.1', 0), ModelHandler)
    speech = http.server.ThreadingHTTPServer(('127.0.0.1', 0), SpeechHandler)
    for server in (model, speech):
        threading.Thread(target=server.serve_forever, daemon=True).start()
    with tempfile.TemporaryDirectory() as tmp:
        port = free_port(); base = f'http://127.0.0.1:{port}'
        env = os.environ.copy()
        env.update({'SHADOW_TELEMETRY':'synthetic', 'SHADOW_LISTEN':f'127.0.0.1:{port}',
                    'SHADOW_DATA_DIR':tmp, 'SHADOW_LLM_ENDPOINT':f'http://127.0.0.1:{model.server_port}/v1/chat/completions',
                    'SHADOW_LLM_MODEL':'mock', 'SHADOW_TTS_PROVIDER':'openrouter',
                    'SHADOW_TTS_ENDPOINT':f'http://127.0.0.1:{speech.server_port}/api/v1/audio/speech',
                    'SHADOW_TTS_KEY':'test-only', 'SHADOW_TTS_MODEL':'mock-tts',
                    'SHADOW_TTS_CONTROLLER_VOICE':'controller-voice', 'SHADOW_TTS_PILOT_VOICE':'pilot-voice'})
        child = subprocess.Popen([str(root/'target/debug/shadow-tower')], cwd=root, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            def state():
                with urllib.request.urlopen(base+'/state', timeout=2) as response: return json.load(response)
            s = wait_for(lambda: (v if len((v:=state())['snapshot']['transmissions']) >= 2 else None))
            controller, pilot = s['snapshot']['transmissions'][:2]
            assert controller['speaker'] == 'controller' and controller['audio_status'] == 'ready'
            assert controller['audio_url'].endswith('.mp3')
            with urllib.request.urlopen(base+controller['audio_url']) as response:
                assert response.headers.get_content_type() == 'audio/mpeg' and response.read().startswith(b'ID3')
            assert pilot['speaker'] == 'pilot' and pilot['audio_status'] == 'unavailable' and pilot['audio_url'] is None
            assert [body['voice'] for _, body in calls[:2]] == ['controller-voice', 'pilot-voice']
            assert all(auth == 'Bearer test-only' and body['response_format'] == 'mp3' and body['model'] == 'mock-tts' for auth, body in calls[:2])
            assert (Path(tmp)/controller['audio_url'].lstrip('/')).exists()
            assert not (Path(tmp)/'audio'/f"{pilot['id']}.mp3").exists()
            print('PASS: hosted speech requests distinct voices, serves MP3, rejects non-audio response')
        finally:
            child.terminate()
            try: child.wait(timeout=5)
            except subprocess.TimeoutExpired: child.kill(); child.wait()
    model.shutdown(); speech.shutdown()

if __name__ == '__main__': main()
