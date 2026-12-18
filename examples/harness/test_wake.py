"""Run from repo root: python3 examples/harness/test_wake.py path/to/ultra"""
import http.server
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time

requests = []


class Backend(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        requests.append(json.loads(self.rfile.read(int(self.headers['Content-Length']))))
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b'{"choices":[{"message":{"content":"mock handoff"}}]}')


def wait_for(predicate):
    deadline = time.monotonic() + 5
    while not predicate():
        if time.monotonic() >= deadline:
            raise AssertionError('timed out waiting for handoff')
        time.sleep(0.02)


with tempfile.TemporaryDirectory() as tmp, http.server.HTTPServer(('127.0.0.1', 0), Backend) as api:
    threading.Thread(target=api.serve_forever, daemon=True).start()
    root = Path(tmp)
    inbox = root / 'inbox.txt'
    pause = root / 'paused'
    pause.touch()
    env = dict(os.environ, HARNESS_WAKE_DIR=tmp, HARNESS_WAKE_MODEL='mock',
               HARNESS_WAKE_URL=f'http://127.0.0.1:{api.server_port}/')
    env.pop('HARNESS_WAKE_KEY', None)
    with subprocess.Popen([sys.argv[1], 'run', 'examples/harness'], env=env,
                          stdin=subprocess.PIPE, stdout=subprocess.DEVNULL) as proc:
        try:
            for i in range(5):
                staging = root / 'staging'
                staging.write_text(f'task {i}')
                staging.rename(inbox)
                if i == 0:
                    time.sleep(0.25)
                    assert inbox.exists() and not requests
                    pause.unlink()
                if i < 4:
                    wait_for(lambda: len(list(root.glob('result-*.json'))) == i + 1)
            time.sleep(0.25)
            assert inbox.exists() and len(requests) == 4
            assert all('tools' not in q and q['max_tokens'] == 256 for q in requests)
            assert all(json.loads(p.read_text())['reply'] == 'mock handoff'
                       for p in root.glob('result-*.json'))
        finally:
            proc.terminate()
            proc.wait(timeout=5)
    # New harness process, same mailbox, same UTC day: no fifth request.
    with subprocess.Popen([sys.argv[1], 'run', 'examples/harness'], env=env,
                          stdin=subprocess.PIPE, stdout=subprocess.DEVNULL) as proc:
        try:
            wait_for(lambda: len(list(root.glob('result-*.json'))) == 5)
            assert len(requests) == 4
            assert any(json.loads(p.read_text())['status'] == 'budget_exhausted'
                       for p in root.glob('result-*.json'))
        finally:
            proc.terminate()
            proc.wait(timeout=5)
    api.shutdown()
print('wake pause, dispatch, results, and budget passed')
