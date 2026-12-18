"""Exercise the actual executable, TypeScript (Node 22.18+) and Python over loopback."""
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading

ROOT = Path(__file__).resolve().parents[1]
EXE = Path(sys.argv[1]).resolve()
KEY = "only-local-test-credential-12345"
TEXT = "第一行\n第二行 🔔"
EVENT = "test-run-17"


class Receiver(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        message = (json.loads(body) if self.headers.get_content_type() == "application/json"
                   else {"content": body.decode()})
        self.server.calls.append((self.path, self.headers.get("Authorization"),
                                  self.headers.get("Idempotency-Key"), message))
        self.send_response(self.server.code)
        if self.server.code == 307:
            self.send_header("Location", "/unexpected")
        self.end_headers()
        self.wfile.write(self.server.reply)


def run(*args, ok=True, stdin="", **extra):
    env = dict(os.environ, TELEBELL_URL=url, TELEBELL_PUSH_KEY=KEY)
    env.pop("TELEBELL_BOT_TOKEN", None)
    proc = subprocess.run(args, cwd=tmp, env={**env, **extra}, input=stdin, capture_output=True,
                          text=True, encoding="utf-8", timeout=10)
    assert (proc.returncode == 0) == ok, (args[0], proc.stderr)
    for secret in (KEY, TEXT, "private-reply"):
        assert secret not in proc.stdout + proc.stderr
    if args[0] == EXE and "send" in args and server.code == 503 and extra == {}:
        assert "bind the owner" in proc.stderr
    return proc.stdout.strip()


with tempfile.TemporaryDirectory(dir=ROOT) as tmp, HTTPServer(("127.0.0.1", 0), Receiver) as server:
    url = f"http://127.0.0.1:{server.server_port}/notify"
    server.calls = []
    server.code = 202
    server.reply = b'{"id":17}'
    threading.Thread(target=server.serve_forever, daemon=True).start()
    assert run(EXE, "send", "--", "-test") == "17"
    assert server.calls.pop() == ("/notify", "Bearer " + KEY, None, {"content": "-test"})
    assert not list(Path(tmp).iterdir())
    run(EXE, "init", "--env")
    config = Path(tmp) / "telebell.toml"
    assert config.read_bytes() == (ROOT / "telebell.example.toml").read_bytes()
    run(EXE, "check", TELEBELL_BOT_TOKEN="42:test-only-bot-token")
    config.write_text("broken config")
    run(EXE, "init", ok=False)
    assert config.read_text() == "broken config"
    for args in [("send", "--title"), ("send", "--idempotency-key", "bad id", "text"),
                 ("send", "a", "b"), ("send", "--config", "x"), ("send",)]:
        run(EXE, *args, ok=False)
    run(EXE, "send", ok=False, stdin="x" * 32769)
    assert not server.calls

    js = (ROOT / "clients/telebell.ts").as_uri()
    src = str(ROOT / "clients")
    callers = [
        [EXE, "send", "--title", "测试", "--idempotency-key", EVENT],
        [sys.executable, "-B", "-c", f"import sys; sys.path.insert(0,{src!r}); "
         "from telebell import notify; "
         f"print(notify(sys.stdin.read(),title='测试',idempotency_key='{EVENT}'))"],
        ["node", "--input-type=module", "-e", f"import {{notify}} from '{js}'; "
         "import {readFileSync} from 'node:fs'; "
         "console.log(await notify(readFileSync(0, 'utf8'), "
         f"{{title:'测试',idempotencyKey:'{EVENT}'}}));"],
    ]
    expected = ("/notify", "Bearer " + KEY, EVENT, {"content": TEXT, "title": "测试"})
    for cmd in callers:
        run(*cmd, ok=False, stdin=TEXT, TELEBELL_PUSH_KEY="")
        run(*cmd, ok=False, stdin=TEXT, TELEBELL_URL=url + "?unsafe=1")
        assert not server.calls
        for code, reply, success in [(202, b'{"id":17}', True), (202, b'{"id":false}', False),
                                     (202, b'private-reply', False), (401, b'private-reply', False),
                                     (307, b'', False), (503, b'{"error":"unbound"}', False)]:
            server.code, server.reply = code, reply
            result = run(*cmd, ok=success, stdin=TEXT)
            assert result == ("17" if success else "")
            assert server.calls == [expected]
            server.calls.clear()
        print(Path(cmd[0]).name, "CLI / HTTP contract OK")
    server.shutdown()
