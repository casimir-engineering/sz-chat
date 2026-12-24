"""A stand-in for the relay of a feedback channel, on this computer only and for one throwaway channel.

relay.py key <file>      makes the channel's key and prints its public half
relay.py serve <file>    keeps items in memory; whoever asks for the channel gets it"""

import base64
import hashlib
import json
import os
import pathlib
import sys
import threading
import time
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305

HOST, PORT, NAME = "http://127.0.0.1:47312", 47312, "Test channel"
P = 2**255 - 19


def b64(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def public(private):
    return X25519PrivateKey.from_private_bytes(private).public_key().public_bytes_raw()


def grant(identity, key):
    """The channel's link, sealed to one device."""
    y = int.from_bytes(identity, "little") & (2**255 - 1)
    curve = ((1 + y) * pow(1 - y, P - 2, P) % P).to_bytes(32, "little")
    once = os.urandom(32)
    head = b"SZFG\x01" + public(once)
    shared = X25519PrivateKey.from_private_bytes(once).exchange(X25519PublicKey.from_public_bytes(curve))
    sealer = hashlib.blake2b(b"SZFriends feedback grant seal v1" + head[5:] + identity, key=shared, digest_size=32).digest()
    fields = {"v": "1", "host": HOST, "name": NAME, "key": b64(key)}
    link = "szchat://channel?" + urllib.parse.urlencode(fields, quote_via=urllib.parse.quote, safe="")
    return b64(head + ChaCha20Poly1305(sealer).encrypt(bytes(12), link.encode(), head))


items, news = [], threading.Condition()  # (n, id, time, bytes)


class Relay(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def answer(self, status, body=b"", kind="application/json"):
        body = json.dumps(body).encode() if isinstance(body, dict) else body
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        item = self.rfile.read(int(self.headers["Content-Length"]))
        name = hashlib.sha256(item).digest()[:16].hex()
        with news:
            if not any(i[1] == name for i in items):
                items.append((len(items) + 1, name, int(time.time() * 1000), item))
            news.notify_all()
        self.answer(200, {"id": name})

    def do_GET(self):
        url = urllib.parse.urlparse(self.path)
        ask = {k: int(v[0]) for k, v in urllib.parse.parse_qs(url.query).items()}
        proof = self.headers.get("Authorization", "")
        if url.path == "/v1/feedback/grant":
            who = proof.split(" ")[-1].split(".")[0]
            return self.answer(200, {"grant": grant(base64.urlsafe_b64decode(who + "="), self.server.key)})
        if url.path in ("/v1/feedback", "/v1/feedback/wait"):
            fresh = lambda: [i for i in items if i[0] > ask.get("after", 0)]
            with news:
                if url.path.endswith("wait"):
                    news.wait_for(fresh, 50)
                there = fresh()[:ask.get("limit", 100)]
            return self.answer(200, {"items": [dict(n=n, id=name, received_at_ms=at, size=len(item)) for n, name, at, item in there],
                                     "next": there[-1][0] if there else ask.get("after", 0), "removed": 0})
        found = next((i for i in items if i[1] == url.path.rsplit("/", 1)[-1]), None)
        self.answer(200, found[3], "application/octet-stream") if found else self.answer(404, {"error": "Not found"})


if __name__ == "__main__":
    file = pathlib.Path(sys.argv[2])
    if sys.argv[1] == "key":
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(os.urandom(32))
        print(b64(public(file.read_bytes())))
    else:
        server = ThreadingHTTPServer(("127.0.0.1", PORT), Relay)
        server.key = file.read_bytes()
        server.serve_forever()
