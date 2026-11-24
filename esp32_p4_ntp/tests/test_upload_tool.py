"""Run the real host upload tool against a local HTTP fixture, never a device."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import threading

root = Path(__file__).resolve().parents[2]
requests = []
mode = 'normal'


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        assert self.path == '/api/update'
        body = json.dumps(dict(enabled=True, busy=False, pending_verify=False,
                               receiver='UBX', max_image_bytes=0x1e0000)).encode()
        self.send_response(200)
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        assert self.path == '/api/update'
        data = self.rfile.read(int(self.headers['Content-Length']))
        requests.append((data, self.headers.get('X-Update-Key')))
        if mode == 'redirect':
            self.send_response(307)
            self.send_header('Location', '/must-not-follow')
            body = b'{"error":"redirect refused"}'
        elif mode == 'reject':
            self.send_response(400)
            body = b'{"error":"image rejected"}'
        else:
            self.send_response(200)
            body = b'{"ok":true,"rebooting":true}'
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)


server = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
thread = threading.Thread(target=server.serve_forever, daemon=True)
thread.start()
try:
    with tempfile.TemporaryDirectory(prefix='p4-upload-tool-') as folder:
        image = bytearray(6000)
        image[0] = 0xe9
        struct.pack_into('<16sIIII', image, 288, b'PICO_TIME_P4_OTA', 1, 1, 1, 0)
        app, key = Path(folder)/'app.bin', Path(folder)/'key'
        app.write_bytes(image)
        key.write_text('a'*64+'\n')
        command = [sys.executable, str(root/'esp32_p4_ntp/tools/upload.py'),
                   f'http://127.0.0.1:{server.server_port}', str(app), '--key-file', str(key)]
        result = subprocess.run(command, capture_output=True, text=True)
        assert result.returncode == 0, result.stderr
        assert requests == [(image, 'a'*64)]
        assert 'a'*64 not in result.stdout+result.stderr
        assert 'rebooting' in result.stdout
        requests.clear()
        struct.pack_into('<I', image, 308, 0)
        app.write_bytes(image)
        result = subprocess.run(command, capture_output=True, text=True)
        assert result.returncode != 0 and not requests
        assert 'wrong GPS receiver' in result.stderr
        struct.pack_into('<I', image, 308, 1)
        app.write_bytes(image)
        for mode in ('reject', 'redirect'):
            requests.clear()
            result = subprocess.run(command, capture_output=True, text=True)
            assert result.returncode != 0 and len(requests) == 1
            assert 'a'*64 not in result.stdout+result.stderr
finally:
    server.shutdown()
    server.server_close()
    thread.join()
print('P4 host uploader: exact HTTP body/key, variant preflight, rejected update, no redirect or credential logging passed')
