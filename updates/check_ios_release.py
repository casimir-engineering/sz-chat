#!/usr/bin/env python3
"""Disposable end-to-end iOS release check. Uses a synthetic IPA and no real device or account."""
from pathlib import Path
import plistlib
import subprocess
import tempfile
import threading
from urllib.parse import urlsplit
from urllib.request import build_opener, ProxyHandler
from unittest.mock import patch

from github_emulator import GitHubServer
import ios_adhoc as ota
from test_ios_adhoc import Fixture


def run(root):
    f = Fixture(root)
    f.generate()
    f.pack()
    ios = Path(__file__).resolve().parents[1] / "ios/Friends"
    tool = root / "feed"
    subprocess.run(["swiftc", "-D", "SZ_ADHOC", "Sources/AdHocUpdates.swift", "Tests/AdHocFeedTests.swift",
                    "-o", tool], cwd=ios, check=True)
    subprocess.run([tool], cwd=ios, check=True)
    with GitHubServer(("127.0.0.1", 0), root, latest=f.stage.name) as server:
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            # GitHub's redirect sequence is simulated on one dedicated loopback origin.
            base = f"http://127.0.0.1:{server.server_port}{server.release_path}/latest/download/"
            client = build_opener(ProxyHandler({}))
            def download(name, path, limit):
                assert name in (ota.MANIFEST, ota.ASSET)
                with client.open(base + name, timeout=5) as response:
                    data = response.read(limit + 1)
                    assert len(data) <= limit
                    path.write_bytes(data)

            with patch.object(ota.mirror, "KEY", f.public):
                invite = root / "invites"
                ota.verify(f.stage, *f.creds, output=invite)
                for i, origin in enumerate(ota.ORIGINS):
                    site = root / str(i) / "sz-chat"
                    site.parent.mkdir()
                    ota.pull(site, origin, *f.creds, download=download)
                    signed = site / "ios/latest" / ota.MANIFEST
                    subprocess.run([tool, f.public, signed], cwd=ios, check=True)
                    link = urlsplit(invite.read_text().splitlines()[i])
                    assert link.scheme == "https" and link.hostname == urlsplit(origin).hostname
                    page = site.parent / link.path.lstrip("/")
                    assert page.name == "index.html" and b"itms-services:" in page.read_bytes()
                    package = page.with_name("SZChat.ipa")
                    manifest = plistlib.loads(page.with_name("manifest.plist").read_bytes())
                    asset = manifest["items"][0]["assets"][0]
                    assert asset["url"] == origin + link.path.removesuffix("index.html") + package.name
                    assert package.read_bytes() == f.ipa.read_bytes()
        finally:
            server.shutdown()
            worker.join()
    print("Both mirrors verified through local GitHub redirects, Swift feed validation and OTA package lookup")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as temp:
        run(Path(temp))
