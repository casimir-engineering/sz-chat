"""A small update of the published app, before small updates are published: this throwaway machine answers for GitHub
itself, with a certificate that only it trusts, and gives the feed signed for the release.

published.py <trial>   with <build>/ of both, the feed and what changed, as small.py takes them"""

import datetime
import http.server
import os
import pathlib
import re
import runpy
import ssl
import subprocess
import sys

NAME, HOST = "SZChat-windows-x64", "github.com"

if sys.argv[1] == "serve":
    trial = runpy.run_path(str(pathlib.Path(__file__).resolve().parents[1] / "trial.py"))
    base = "/casimir-engineering/sz-chat/releases/latest/download"

    class Secure(http.server.ThreadingHTTPServer):
        def __init__(self, address, handler):
            class Named(handler):
                def do_GET(self):
                    if self.path.startswith(base + "/"):
                        self.path = self.path[len(base):]
                    super().do_GET()

            super().__init__(("127.0.0.1", 443), Named)
            context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            context.load_cert_chain("here.pem")
            self.socket = context.wrap_socket(self.socket, server_side=True)

    http.server.ThreadingHTTPServer = Secure
    trial["serve"](pathlib.Path(sys.argv[2]))
    sys.exit()

if not os.environ.get("GITHUB_ACTIONS"):
    sys.exit("Only for a throwaway machine.")

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.x509.oid import ExtendedKeyUsageOID, NameOID

# The other two places the app asks, as its own source names them.
mirrors = re.findall(r'u"https://([^/"]+)/sz-chat/"', (pathlib.Path(__file__).resolve().parents[2] / "WinUpdate.cpp").read_text(encoding="utf-8"))
assert len(mirrors) == 2
now = datetime.datetime.now(datetime.timezone.utc)
private = ec.generate_private_key(ec.SECP256R1())
name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, "This try")])
made = (x509.CertificateBuilder().subject_name(name).issuer_name(name).public_key(private.public_key())
        .serial_number(x509.random_serial_number()).not_valid_before(now - datetime.timedelta(hours=1)).not_valid_after(now + datetime.timedelta(hours=3))
        .add_extension(x509.SubjectAlternativeName([x509.DNSName(HOST)]), False)
        .add_extension(x509.BasicConstraints(True, None), True)
        .add_extension(x509.ExtendedKeyUsage([ExtendedKeyUsageOID.SERVER_AUTH]), False).sign(private, hashes.SHA256()))
public = made.public_bytes(serialization.Encoding.PEM)
pathlib.Path("here.pem").write_bytes(private.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()) + public)
pathlib.Path("here.crt").write_bytes(public)
subprocess.run(["certutil", "-addstore", "Root", "here.crt"], check=True, stdout=subprocess.DEVNULL)
with open(r"C:\Windows\System32\drivers\etc\hosts", "a") as file:
    file.write("\n127.0.0.1 " + HOST + "".join(f"\n127.0.0.2 {m}" for m in mirrors) + "\n")

source = pathlib.Path(__file__).with_name("small.py").read_text(encoding="utf-8")
serving = 'str(root / "desktop/SZChat/windows/trial.py"), "serve"'
assert serving in source and '(trial / old / f"{NAME}.tree").read_bytes()' in source
exec(compile(source.replace(serving, 'str(root / "desktop/SZChat/windows/try/published.py"), "serve"'), "small.py", "exec"))
