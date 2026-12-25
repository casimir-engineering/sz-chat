"""An update signed with a throwaway key, to try the updater on one computer.

trial.py key <folder>            a new key pair
trial.py sign <folder> <build>   the feed for <folder>/<build>/SZChat-windows-x64.exe
trial.py serve <folder>          serves the feed on 127.0.0.1:8471
"""

import base64
import hashlib
import http.server
import json
import pathlib
import re
import shutil
import sys

NAME = "SZChat-windows-x64"


def key(folder):
    from cryptography.hazmat.primitives import serialization as form
    from cryptography.hazmat.primitives.asymmetric import ec

    folder.mkdir(parents=True, exist_ok=True)
    private = ec.generate_private_key(ec.SECP256R1())
    (folder / "private.pem").write_bytes(
        private.private_bytes(form.Encoding.PEM, form.PrivateFormat.PKCS8, form.NoEncryption())
    )
    public = private.public_key().public_bytes(form.Encoding.DER, form.PublicFormat.SubjectPublicKeyInfo)
    (folder / "public.txt").write_text(base64.b64encode(public).decode())


def sign(folder, build):
    from cryptography.hazmat.primitives import hashes, serialization
    from cryptography.hazmat.primitives.asymmetric import ec

    package = (folder / str(build) / f"{NAME}.exe").read_bytes()
    release = {"schema": 1, "platform": "windows-x64", "build": build, "version": "0.5.0", "size": len(package),
               "sha256": hashlib.sha256(package).hexdigest(), "file": f"{build}.exe", "notes": "A trial."}
    release |= changes(folder, build)
    payload = json.dumps(release, separators=(",", ":")).encode()
    private = serialization.load_pem_private_key((folder / "private.pem").read_bytes(), None)
    signature = private.sign(payload, ec.ECDSA(hashes.SHA256()))
    (folder / f"{NAME}.json").write_text(json.dumps(
        {"payload": base64.b64encode(payload).decode(), "signature": base64.b64encode(signature).decode()}))


def changes(folder, build):
    """What changed since the build before it, as a release makes it."""
    sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[3] / "updates"))
    import deltas

    bases = folder / "bases"
    bases.mkdir(exist_ok=True)
    shutil.copyfile(folder / str(build - 1) / f"{NAME}.tree", bases / f"{build - 1}.tree")
    entries, target, made = deltas.make("windows-x64", folder / str(build) / f"{NAME}.exe", build, bases, folder / "changes",
                                        folder / str(build) / f"{NAME}-plain.exe")
    print("what changed:", entries, "leads to", target, flush=True)
    for path in made:
        shutil.move(path, folder / path.name)
    shutil.rmtree(folder / "changes")
    shutil.rmtree(bases)
    return {"deltas": entries, "target": target} if entries else {}


def serve(folder):
    build = max(int(item.name) for item in folder.iterdir() if item.name.isdigit())

    class Feed(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path == f"/{NAME}.json":
                body = (folder / f"{NAME}.json").read_bytes()
            elif self.path == f"/{NAME}.exe":
                body = (folder / str(build) / f"{NAME}.exe").read_bytes()
            elif re.fullmatch(rf"/{NAME}-from-\d+\.zst", self.path) and (folder / self.path[1:]).exists():
                body = (folder / self.path[1:]).read_bytes()
            else:
                self.send_error(404)
                return
            asked = re.fullmatch(r"bytes=(\d+)-(\d+)", self.headers.get("Range", ""))
            whole = len(body)
            self.send_response(206 if asked else 200)
            if asked:
                first, last = int(asked[1]), min(int(asked[2]), whole - 1)
                body = body[first:last + 1]
                self.send_header("Content-Range", f"bytes {first}-{last}/{whole}")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    http.server.ThreadingHTTPServer(("127.0.0.1", 8471), Feed).serve_forever()


if __name__ == "__main__":
    folder = pathlib.Path(sys.argv[2])
    {"key": key, "sign": sign, "serve": serve}[sys.argv[1]](folder, *map(int, sys.argv[3:]))
