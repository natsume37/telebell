"""Loopback-only HTTPS ingress smoke test. Run via cargo test local_https_proxy."""
import http.client
import http.server
import json
import os
from pathlib import Path
import ssl
import subprocess
import sys
import threading

HOST = "127.0.0.1"
BACKEND = int(sys.argv[1])
DIR = Path(sys.argv[2])
KEY = DIR / "key.pem"
CERT = DIR / "cert.pem"
HOOK = "X-Telegram-Bot-Api-Secret-Token"
paths = {"/telegram"}


class Proxy(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        if self.path not in paths:
            self.send_error(404)
            return
        conn = http.client.HTTPConnection(HOST, BACKEND, timeout=5)
        try:
            data = self.rfile.read(int(self.headers["Content-Length"]))
            conn.request("POST", self.path, data, dict(self.headers))
            resp = conn.getresponse()
            self.send_response(resp.status)
            self.end_headers()
            self.wfile.write(resp.read())
        finally:
            conn.close()


def submit(path, data, headers, expected):
    conn = http.client.HTTPSConnection(HOST, server.server_port, context=client, timeout=5)
    try:
        conn.request("POST", path, json.dumps(data), {"Content-Type": "application/json", **headers})
        result = conn.getresponse()
        if result.status != expected:
            raise RuntimeError(f"{path} received {result.status}, expected {expected}")
    finally:
        conn.close()


subprocess.run([
    "openssl", "req", "-x509", "-nodes", "-newkey", "rsa:2048", "-days", "1",
    "-keyout", KEY, "-out", CERT, "-subj", f"/CN={HOST}", "-addext", f"subjectAltName=IP:{HOST}"
], check=True, stderr=subprocess.PIPE)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(CERT, KEY)
client = ssl.create_default_context(cafile=str(CERT))
with http.server.HTTPServer((HOST, 0), Proxy) as server:
    server.socket = context.wrap_socket(server.socket, server_side=True)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        update = {"update_id": 9, "message": {
            "from": {"id": 123, "is_bot": False},
            "chat": {"id": 123, "type": "private"}, "text": "/start"
        }}
        auth = {"Authorization": "Bearer " + os.environ["TEST_PUSH_KEY"]}
        hook = {HOOK: os.environ["TEST_HOOK"]}
        event = {"content": "smoke test"}
        submit("/telegram", update, auth, 401)
        submit("/telegram", update, hook, 200)
        submit("/notify", event, auth, 404)
        paths.add("/notify")
        submit("/notify", event, hook, 401)
        submit("/notify", event, auth, 202)
    finally:
        server.shutdown()
        thread.join()
