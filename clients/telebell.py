"""Single-file TeleBell client. Python 3.9+, standard library only."""
import http.client
import json
import os
import re
from typing import Optional
from urllib.parse import urlsplit


def notify(content: str, *, title: Optional[str] = None,
           idempotency_key: Optional[str] = None) -> int:
    """Submit a notification once and return its accepted ID."""
    key = os.environ.get("TELEBELL_PUSH_KEY", "")
    if not re.fullmatch(r"[!-~]{24,256}", key):
        raise ValueError("Invalid TELEBELL_PUSH_KEY")
    try:
        url = urlsplit(os.environ.get("TELEBELL_URL", "http://127.0.0.1:8787/notify"))
        port = url.port
        if (url.scheme not in ("http", "https") or not url.hostname or url.username is not None
                or url.query or url.fragment or not url.path.endswith("/notify")):
            raise ValueError
    except ValueError:
        raise ValueError("Invalid TELEBELL_URL") from None

    headers = {"Authorization": "Bearer " + key, "Content-Type": "application/json"}
    if idempotency_key is not None:
        if not re.fullmatch(r"[!-~]{1,128}", idempotency_key):
            raise ValueError("Invalid event ID")
        headers["Idempotency-Key"] = idempotency_key
    data = {"content": content}
    if title is not None:
        data["title"] = title
    client = http.client.HTTPSConnection if url.scheme == "https" else http.client.HTTPConnection
    conn = client(url.hostname, port, timeout=5)
    try:
        conn.request("POST", url.path, json.dumps(data, ensure_ascii=False).encode("utf-8"), headers)
        response = conn.getresponse()
        if response.status != 202:
            raise RuntimeError(f"TeleBell HTTP {response.status}")
        receipt = json.loads(response.read(4096))
    except (OSError, http.client.HTTPException, ValueError):
        raise RuntimeError("TeleBell request failed or invalid receipt") from None
    finally:
        conn.close()
    if not isinstance(receipt, dict) or type(receipt.get("id")) is not int or receipt["id"] <= 0:
        raise RuntimeError("Invalid TeleBell receipt")
    return receipt["id"]
