import base64
import hashlib
from http.client import HTTPConnection
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import unittest

from github_emulator import DEFAULT_REPOSITORY, GitHubServer
from mirror import pull
from protocol import encode, unpack


class UpdateTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        work = tempfile.TemporaryDirectory()
        cls.addClassCleanup(work.cleanup)
        cls.key = Path(work.name) / "test-key.pem"
        cls.public_key = Path(work.name) / "test-public.pem"
        subprocess.run(["openssl", "ecparam", "-name", "prime256v1", "-param_enc", "named_curve",
                        "-genkey", "-noout", "-out", cls.key], check=True)
        subprocess.run(["openssl", "pkey", "-in", cls.key, "-pubout",
                        "-out", cls.public_key], check=True)

    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.work = Path(work.name)
        self.stage = self.work / "preview-1"
        self.source = self.work / "release"
        self.payload = b"signed-release-test-artifact"
        self.source.write_bytes(self.payload)
        self.server = GitHubServer(("127.0.0.1", 0), self.work, latest=self.stage.name)
        thread = threading.Thread(target=self.server.serve_forever, kwargs={"poll_interval": 0.02})
        thread.start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(thread.join)
        self.addCleanup(self.server.shutdown)
        self.release_path = f"/{DEFAULT_REPOSITORY}/releases"

    def packager(self, *args, ok=True):
        result = subprocess.run(
            [sys.executable, "-B", Path(__file__).with_name("package_release.py"), *map(str, args)],
            capture_output=True, text=True, timeout=15,
        )
        self.assertEqual(result.returncode == 0, ok, result.stdout + result.stderr)
        return result

    def sign(self, build=29, platform="android-arm64", stage=None, ok=True, notes="A test release", previous=None):
        extra = ("--previous", previous) if previous else ()
        return self.packager("--stage", stage or self.stage, "--key", self.key, "--platform", platform,
                             "--build", build, "--version", "0.5", "--artifact", self.source,
                             "--notes", notes, *extra, ok=ok)

    def verify(self, ok=True, platform=None):
        extra = ("--platform", platform) if platform else ()
        return self.packager("--stage", self.stage, "--verify", "--public-key", self.public_key, *extra, ok=ok)

    def request(self, path, method="GET", headers=None):
        conn = HTTPConnection(*self.server.server_address, timeout=2)
        try:
            conn.request(method, path, headers=headers or {})
            response = conn.getresponse()
            return response.status, dict(response.getheaders()), response.read()
        finally:
            conn.close()

    def follow(self, path, method="GET", headers=None):
        status, response, body = self.request(path, method, headers)
        for _ in range(2):
            if status != 302:
                break
            status, response, body = self.request(response["Location"], method, headers)
        return status, response, body

    def test_mirror_activates_complete_releases_only(self):
        root = self.work / "mirror"
        def fetch(name, destination, limit):
            data = (self.stage / name).read_bytes()
            self.assertLessEqual(len(data), limit)
            destination.write_bytes(data)

        self.sign()
        self.sign(31, "macos-arm64")
        pull(root, self.public_key, fetch)
        original = (root / "latest").resolve()
        old = self.stage
        self.stage = self.work / "preview-2"
        self.sign(30)
        self.sign(32, "macos-arm64")
        artifact = self.stage / "SZChat-macos-arm64.zip"
        artifact.write_bytes(b"bad")
        with self.assertRaisesRegex(ValueError, "does not match"):
            pull(root, self.public_key, fetch)
        self.assertEqual((root / "latest").resolve(), original)
        artifact.write_bytes(self.payload)
        pull(root, self.public_key, fetch)
        published = (root / "latest").resolve()
        self.assertNotEqual(original, published)
        self.stage = old
        with self.assertRaisesRegex(ValueError, "rollback"):
            pull(root, self.public_key, fetch)
        self.assertEqual((root / "latest").resolve(), published)

    def test_flat_assets_and_unchanged_signature_protocol(self):
        notes = "Version améliorée 🚀"
        self.sign(notes=notes)
        self.sign(31, "macos-arm64")
        self.verify()
        self.assertEqual({p.name for p in self.stage.iterdir()}, {
            "SZChat-android-arm64.json", "SZChat-android-arm64.apk",
            "SZChat-macos-arm64.json", "SZChat-macos-arm64.zip",
        })

        envelope = (self.stage / "SZChat-android-arm64.json").read_bytes()
        manifest, payload, signature = unpack(envelope, "android-arm64")
        self.assertEqual(manifest, {
            "schema": 1, "platform": "android-arm64", "build": 29, "version": "0.5",
            "size": len(self.payload), "sha256": hashlib.sha256(self.payload).hexdigest(),
            "file": "29.apk", "notes": notes,
        })
        path = self.work / "sig.der"
        path.write_bytes(signature)
        subprocess.run(["openssl", "dgst", "-sha256", "-verify", self.public_key, "-signature", path],
                       input=payload, capture_output=True, check=True)

    def test_tampered_artifact_and_tampered_manifest_fail_verification(self):
        self.sign()
        artifact = self.stage / "SZChat-android-arm64.apk"
        artifact.write_bytes(self.payload[::-1])
        self.verify(ok=False, platform="android-arm64")
        artifact.write_bytes(self.payload)
        path = self.stage / "SZChat-android-arm64.json"
        envelope = json.loads(path.read_bytes())
        payload = json.loads(base64.b64decode(envelope["payload"]))
        payload["notes"] = "Unsigned edit"
        envelope["payload"] = base64.b64encode(encode(payload)).decode()
        path.write_bytes(encode(envelope))
        self.verify(ok=False, platform="android-arm64")

    def test_prevent_repackaging_and_reject_build_rollback(self):
        self.sign()
        self.sign(30, ok=False)
        next_tag = self.work / "preview-2"
        self.sign(29, stage=next_tag, previous=self.stage, ok=False)
        self.sign(28, stage=next_tag, previous=self.stage, ok=False)
        self.sign(30, stage=next_tag, previous=self.stage)
        self.assertEqual(unpack((next_tag / "SZChat-android-arm64.json").read_bytes(), "android-arm64")[0]["build"], 30)

    def test_retry_packaging_with_existing_artifact(self):
        self.stage.mkdir()
        artifact = self.stage / "SZChat-android-arm64.apk"
        artifact.write_bytes(self.payload[::-1])
        self.sign(ok=False)
        self.assertEqual(artifact.read_bytes(), self.payload[::-1])
        artifact.write_bytes(self.payload)
        self.sign()
        self.verify(platform="android-arm64")

    def test_latest_redirects_and_pinned_release(self):
        self.sign()
        latest = f"{self.release_path}/latest/download/SZChat-android-arm64.json"
        status, headers, _ = self.request(latest)
        self.assertEqual(status, 302)
        old_tagged = headers["Location"]
        self.assertEqual(old_tagged, f"{self.release_path}/download/preview-1/SZChat-android-arm64.json")
        status, headers, _ = self.request(old_tagged)
        self.assertEqual((status, headers["Location"]), (302, "/_github_asset/preview-1/SZChat-android-arm64.json"))
        self.assertEqual(self.request(headers["Location"])[0], 200)
        next_tag = self.work / "preview-2"
        self.source.write_bytes(self.payload[::-1])
        self.sign(30, stage=next_tag, previous=self.stage)
        (self.work / "latest-tag").write_text("preview-2\n")
        status, _, manifest = self.follow(latest)
        self.assertEqual(status, 200)
        self.assertEqual(unpack(manifest, "android-arm64")[0]["build"], 30)
        self.assertEqual(self.follow(old_tagged.replace(".json", ".apk"))[2], self.payload)

    def test_ios_assets_exclude_provisioning_data(self):
        self.stage.mkdir()
        base = f"{self.release_path}/latest/download/"
        for suffix, mime in (("json", "application/json"), ("enc", "application/octet-stream")):
            name = "SZChat-ios-adhoc." + suffix
            (self.stage / name).write_bytes(self.payload)
            status, headers, data = self.follow(base + name)
            self.assertEqual((status, headers["Content-Type"], data), (200, mime, self.payload))
        for private in ("SZChat-ios-adhoc.ipa", "SZChat.ipa", "embedded.mobileprovision",
                        "SZChat-development.ipa", "manifest.plist", "invite.txt"):
            (self.stage / private).write_bytes(b"private")
            self.assertEqual(self.request(base + private)[0], 404)

    def test_ranges_at_tagged_asset(self):
        self.sign(31, "macos-arm64")
        path = f"{self.release_path}/download/preview-1/SZChat-macos-arm64.zip"
        full, info, body = self.follow(path)
        self.assertEqual(full, 200)
        self.assertEqual(info["Accept-Ranges"], "bytes")
        self.assertEqual(body, self.payload)
        head, headers, received = self.follow(path, "HEAD", {"Range": "bytes=1-3"})
        self.assertEqual(head, 200)
        self.assertEqual(headers["Content-Length"], str(len(body)))
        self.assertEqual(received, b"")
        for header, start, end in [("bytes=0-0", 0, 0), ("bytes=1-", 1, len(body) - 1),
                                   ("bytes=-4", len(body) - 4, len(body) - 1),
                                   ("bytes=5-838", 5, len(body) - 1)]:
            with self.subTest(header=header):
                status, headers, received = self.follow(path, headers={"Range": header, "If-Range": info["ETag"]})
                self.assertEqual(status, 206)
                self.assertEqual(headers["Content-Range"], f"bytes {start}-{end}/{len(body)}")
                self.assertEqual(received, body[start:end + 1])
        for header in ["bytes=500-", "bytes=3-1", "bytes=-0", "bytes=1-3,6-7"]:
            with self.subTest(header=header):
                status, headers, received = self.follow(path, headers={"Range": header})
                self.assertEqual(status, 416)
                self.assertEqual(headers["Content-Range"], f"bytes */{len(body)}")
                self.assertEqual(received, b"")
        status, _, received = self.follow(path, headers={"Range": "bytes=1-3", "If-Range": '"other"'})
        self.assertEqual((status, received), (200, body))

    def test_input_limits_and_invalid_routes(self):
        self.sign(notes="x" * 1001, ok=False)
        self.sign(notes="🌏" * 1000)
        for path in [f"{self.release_path}/latest/download/SZChat-ios.json", f"{self.release_path}/latest/events",
                     f"{self.release_path}/download/../SZChat-android-arm64.apk", f"{self.release_path}/download/key.pem"]:
            with self.subTest(path=path):
                self.assertEqual(self.request(path)[0], 404)


if __name__ == "__main__":
    unittest.main()
