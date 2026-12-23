"""Synthetic IPA and ephemeral signing material only. No keychain or device."""
import base64
from datetime import datetime, timezone
import hashlib
from http.client import HTTPConnection
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import plistlib
import shutil
import tempfile
import threading
import time
import unittest
from unittest.mock import patch
import zipfile

from cryptography.exceptions import InvalidSignature, InvalidTag
from cryptography.hazmat.primitives import serialization as pem
from cryptography.hazmat.primitives.asymmetric import ec

import ios_adhoc as ota


class Fixture:
    def __init__(self, directory):
        self.directory = directory
        self.access_file = directory / "access"
        self.encryption_key = directory / "encryption-key"
        self.creds = self.access_file, self.encryption_key
        ota.init(*self.creds)
        self.access, self.aes = ota.credentials(*self.creds)
        self.key = directory / "key"
        self.public = directory / "public.pem"
        self.signer = ec.generate_private_key(ec.SECP256R1())
        ota.write(self.key, self.signer.private_bytes(pem.Encoding.PEM, pem.PrivateFormat.PKCS8, pem.NoEncryption()))
        public = self.signer.public_key()
        ota.write(self.public, public.public_bytes(pem.Encoding.PEM, pem.PublicFormat.SubjectPublicKeyInfo))
        ota.write(directory / "public.x963", public.public_bytes(pem.Encoding.X962, pem.PublicFormat.UncompressedPoint))
        self.now = int(time.time())
        self.ipa = directory / "fixture.ipa"
        self.stage = directory / "assets"

    def generate(self, build=42, version="0.5.0", access=None, extra=None):
        with zipfile.ZipFile(self.ipa, "w") as z:
            root = "Payload/SZMessenger.app"
            for path, suffix in ((root, ""), (root + "/PlugIns/ScreenBroadcast.appex", ".ScreenBroadcast")):
                meta = dict(CFBundleIdentifier=ota.BUNDLE+suffix, CFBundleVersion=str(build),
                            CFBundleShortVersionString=version)
                if not suffix:
                    meta["SZAdHocAccess"] = access or self.access
                z.writestr(path + "/Info.plist", plistlib.dumps(meta))
                z.writestr(path + "/embedded.mobileprovision", b"synthetic-device-only")
            if extra:
                z.writestr(extra, b"test")
        self.ipa.chmod(0o600)

    def codesign(self, bundle, work):
        ext = bundle.suffix == ".appex"
        ident = ota.BUNDLE + (".ScreenBroadcast" if ext else "")
        signed = {"com.apple.developer.team-identifier": "TEST", "application-identifier": "TEST." + ident,
                  "com.apple.security.application-groups": ["group.app.shenzhen.messenger.screen"]}
        expiry = datetime.fromtimestamp(self.now + (86400 if ext else 172800), timezone.utc).replace(tzinfo=None)
        profile = dict(Entitlements=dict(signed, **{"get-task-allow": False}), ProvisionedDevices=["fake-only"],
                       TeamIdentifier=["TEST"], ApplicationIdentifierPrefix=["TEST"],
                       DeveloperCertificates=[b"leaf"], Platform=["iOS"], ExpirationDate=expiry)
        return profile, signed, b"leaf", self.now + 259200

    def pack(self, stage=None, **kwargs):
        with patch.object(ota, "signed_bundle", self.codesign), patch.object(ota.mirror, "KEY", self.public):
            return ota.pack(self.ipa, self.key, stage or self.stage, *self.creds, **kwargs)


def swift_fixture(directory):
    """Export only synthetic public files for Swift interop verification."""
    directory.mkdir(mode=0o700)
    with tempfile.TemporaryDirectory() as tmp:
        f = Fixture(Path(tmp))
        f.generate()
        f.pack()
        for path in (f.public, f.directory / "public.x963", f.stage / ota.MANIFEST):
            shutil.copy(path, directory / path.name)


class AdHocTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.f = f = Fixture(Path(work.name))
        f.generate()
        self.m = f.pack()
        pin = patch.object(ota.mirror, "KEY", f.public)
        pin.start()
        self.addCleanup(pin.stop)
        self.root = f.directory / "web" / "sz-chat"
        self.root.mkdir(parents=True)
        self.public = self.root / "ios/latest" / ota.MANIFEST

    def pull(self, stage=None, origin=ota.ORIGINS[0], **kwargs):
        def download(name, path, limit):
            self.assertIn(name, [ota.ASSET, ota.MANIFEST])
            self.assertNotIn(self.root, path.parents)
            source = (stage or self.f.stage) / name
            self.assertLessEqual(source.stat().st_size, limit)
            shutil.copy(source, path)
        return ota.pull(self.root, origin, *self.f.creds, download=download, **kwargs)

    def test_public_pair_and_invite(self):
        f = self.f
        self.assertEqual({a.name for a in f.stage.iterdir()}, {ota.MANIFEST, ota.ASSET})
        manifest, payload = ota.unseal((f.stage / ota.MANIFEST).read_bytes())
        self.assertEqual(manifest, self.m)
        self.assertEqual(set(manifest), {"schema","platform","bundle","version","build","size","sha256","expires"})
        self.assertEqual(self.m["expires"], f.now + 86400)
        raw = f.ipa.read_bytes()
        self.assertEqual(self.m["sha256"], hashlib.sha256(raw).hexdigest())
        self.assertEqual(self.m["size"], len(raw))
        asset = (f.stage / ota.ASSET).read_bytes()
        self.assertEqual(len(asset), len(raw) + 28)
        self.assertEqual(ota.AESGCM(f.aes).decrypt(asset[:12], asset[12:], payload), raw)
        with self.assertRaises(InvalidTag):
            ota.AESGCM(f.aes).decrypt(asset[:12], asset[12:], b"")
        for secret in [f.access.encode(), f.aes, b"synthetic-device-only"]:
            self.assertNotIn(secret, payload + asset)
        self.assertEqual(ota.verify(f.stage, *f.creds), manifest)
        invite = f.directory / "invite"
        ota.verify(f.stage, *f.creds, output=invite)
        self.assertEqual(invite.stat().st_mode & 0o777, 0o600)
        self.assertEqual(invite.read_text().splitlines(), [ota.url(host, f.access, self.m) + "index.html"
                                                           for host in ota.ORIGINS])
        with self.assertRaises(FileExistsError):
            ota.verify(f.stage, *f.creds, output=invite)
        with self.assertRaises(ota.Refused):
            ota.verify(f.stage, *f.creds, output=f.stage / "private")

    def test_both_origins_static_get_head(self):
        from urllib.parse import unquote
        class Quiet(SimpleHTTPRequestHandler):
            def log_message(self, *args):
                pass
        previous = self.root / "latest"
        previous.symlink_to("existing-feed")
        directory = self.root.parent
        with ThreadingHTTPServer(("127.0.0.1", 0), lambda *a: Quiet(*a, directory=directory)) as server:
            t = threading.Thread(target=server.serve_forever, kwargs={"poll_interval": .02})
            t.start()
            try:
                def get(path, method="GET"):
                    http = HTTPConnection(*server.server_address, timeout=3)
                    try:
                        http.request(method, path)
                        r = http.getresponse()
                        self.assertEqual(r.status, 200)
                        return r.read()
                    finally:
                        http.close()
                for host in ota.ORIGINS:
                    self.assertEqual(self.pull(origin=host), self.m)
                    self.assertEqual(os.readlink(previous), "existing-feed")
                    base = f"/sz-chat/ios/{self.f.access}/42/{self.m['sha256']}/"
                    self.assertEqual(get(base + "index.html", "HEAD"), b"")
                    page = get(base + "index.html").decode()
                    self.assertIn('rel="noreferrer"', page)
                    self.assertIn("no-store", page)
                    self.assertIn("itms-services://?action=download-manifest&amp;url=" + host + base + "manifest.plist", unquote(page))
                    data = plistlib.loads(get(base + "manifest.plist"))["items"][0]
                    self.assertEqual(data["assets"], [{"kind": "software-package", "url": host + base + "SZChat.ipa"}])
                    self.assertEqual(data["metadata"]["bundle-identifier"], ota.BUNDLE)
                    self.assertEqual(data["metadata"]["bundle-version"], "42")
                    self.assertEqual(get(base + "SZChat.ipa"), self.f.ipa.read_bytes())
                    self.assertEqual(get("/sz-chat/ios/latest/" + ota.MANIFEST),
                                     (self.f.stage / ota.MANIFEST).read_bytes())
            finally:
                server.shutdown()
                t.join()

    def test_rollback_expiry_pruning_and_repair(self):
        f = self.f
        self.pull()
        original = self.public.read_bytes()
        ipa = next(self.root.rglob("*.ipa"))
        self.assertEqual(ipa.stat().st_mode & 0o777, 0o640)
        ipa.write_bytes(b"broken")
        self.pull()
        self.assertEqual(ipa.read_bytes(), f.ipa.read_bytes())
        for number in (41,42):
            f.generate(number, "0.6")
            stage = f.directory / str(number)
            f.pack(stage)
            with self.assertRaises(ota.Refused):
                self.pull(stage)
            self.assertEqual(original, self.public.read_bytes())
        f.generate(43, "1")
        newer = f.directory / "43"
        m = f.pack(newer, expires=f.now+3600)
        self.assertEqual(self.pull(newer), m)
        self.assertFalse(ipa.exists())
        # Simulate recovery without private state and an immediate network outage.
        (self.root / "ios/.last").unlink()
        with self.assertRaises(FileNotFoundError):
            self.pull(f.directory / "offline", clock=lambda: f.now + 3600)
        self.assertFalse(self.public.exists())
        self.assertFalse(list(self.root.rglob("*.ipa")))
        with self.assertRaises(ota.Refused):
            self.pull(clock=lambda: f.now + 3601)
        with self.assertRaises(ota.Refused):
            ota.verify(newer, *f.creds, clock=lambda: f.now + 3600)

    def test_corruption_and_wrong_keys(self):
        f = self.f
        file = f.stage / ota.ASSET
        valid = file.read_bytes()
        file.write_bytes(valid[:-1] + bytes([valid[-1]^1]))
        with self.assertRaises(InvalidTag):
            self.pull()
        self.assertFalse(self.public.exists())
        file.write_bytes(valid)
        wrapper = json.loads((f.stage / ota.MANIFEST).read_bytes())
        wrapper["payload"] = base64.b64encode(ota.encode(dict(self.m, build=43))).decode()
        with self.assertRaises(InvalidSignature):
            ota.unseal(ota.encode(wrapper))
        duplicate = b'{"signature":"bad",' + ota.encode(wrapper)[1:]
        with self.assertRaises(ValueError):
            ota.unseal(duplicate)
        bad = f.directory / "bad"
        ota.write(bad, os.urandom(32))
        with self.assertRaises(InvalidTag):
            ota.verify(f.stage, f.access_file, bad)
        f.access_file.write_text("0"*64 + "\n")
        with self.assertRaises(ota.Refused):
            ota.verify(f.stage, *f.creds)
        with self.assertRaises(ota.Refused):
            f.pack(f.directory / "bad-access")

    def test_cli_private_output(self):
        from contextlib import redirect_stderr, redirect_stdout
        from io import StringIO
        f = self.f
        output = f.directory / "invite"
        args = ["invite", "--stage", f.stage, "--access-file", f.access_file, "--encryption-key",
                f.encryption_key, "--output", output]
        captured = StringIO()
        with redirect_stdout(captured), redirect_stderr(captured):
            ota.main(list(map(str, args)))
            with self.assertRaises(SystemExit):
                ota.main(list(map(str, args)))
        self.assertNotIn(f.access, captured.getvalue())
        self.assertNotIn("https://", captured.getvalue())
        self.assertEqual(output.stat().st_mode & 0o777, 0o600)

    def test_unsafe_files(self):
        f = self.f
        with self.assertRaises(FileExistsError):
            ota.init(*f.creds)
        with self.assertRaises(ota.Refused):
            self.pull(origin="https://friends.meerkat.orgabots.com.evil.invalid")
        with self.assertRaises(ota.Refused):
            self.pull(staging=self.root)
        f.encryption_key.chmod(0o644)
        with self.assertRaises(ota.Refused):
            ota.credentials(*f.creds)
        f.encryption_key.chmod(0o600)
        fake = f.directory / "link"
        fake.symlink_to(f.access_file)
        with self.assertRaises(OSError):
            ota.credentials(fake, f.encryption_key)
        for extra in ("../outside", "Payload/SZMessenger.app/../other", "Payload/Other.app/Info.plist"):
            f.generate(extra=extra)
            with self.assertRaises(ota.Refused):
                f.pack()
        for short in ("beta", "0.5.1.2", "2"*65):
            f.generate(version=short)
            with self.assertRaises(ota.Refused):
                f.pack()

    def test_provisioning_policy(self):
        f = self.f
        for bad in ("debug", "enterprise", "nodevices", "unrelated", "expired", "development-push", "signer"):
            def wrong(bundle, work):
                profile, ent, leaf, until = Fixture.codesign(f, bundle, work)
                if bundle.suffix == ".appex":
                    if bad == "debug":
                        profile["Entitlements"]["get-task-allow"] = True
                    if bad == "enterprise":
                        profile["ProvisionsAllDevices"] = True
                    if bad == "nodevices":
                        del profile["ProvisionedDevices"]
                    if bad == "unrelated":
                        profile["ProvisionedDevices"] = ["different"]
                    if bad == "expired":
                        profile["ExpirationDate"] = datetime(2001,1,1)
                    if bad == "development-push":
                        ent["aps-environment"] = "development"
                    if bad == "signer":
                        leaf = b"other"
                return profile, ent, leaf, until
            with patch.object(f, "codesign", wrong), self.assertRaises(ota.Refused):
                f.pack(f.directory / bad)


if __name__ == "__main__":
    unittest.main()
