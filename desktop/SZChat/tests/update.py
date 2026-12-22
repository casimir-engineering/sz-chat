"""Run from the desktop checkout with the adjacent updates/ directory, never with a live app."""
import os
from pathlib import Path
import plistlib
import runpy
import subprocess as sp
import sys
import tempfile
import threading

desktop = Path(__file__).resolve().parents[2]
os.chdir(desktop)
feed = desktop.parent / "updates"
sys.path.insert(0, str(feed))
from github_emulator import GitHubServer, GitHubHandler

deploy = runpy.run_path("SZChat/deploy-mac.py")


def run(*args):
    result = sp.run(args, capture_output=True, text=True)
    if result.returncode:
        raise SystemExit(result.stderr or result.stdout)
    return result.stdout


def wait():
    run("python3", ".agents/skills/process-inbox/scripts/workspace.py", "build-wait")


def fixture(parent, number):
    bundle = parent / "SZ Chat.app"
    contents = bundle / "Contents"
    programs = contents / "MacOS"
    programs.mkdir(parents=True)
    executable = programs / "SZ Chat"
    helper = programs / "szchat-helper"
    for path in (executable, helper):
        path.write_bytes((root / "executable").read_bytes())
        path.chmod(0o755)
    (contents / "Info.plist").write_bytes(plistlib.dumps({
        "CFBundlePackageType": "APPL", "CFBundleIdentifier": "app.shenzhen.szchat",
        "CFBundleVersion": str(number), "CFBundleExecutable": "SZ Chat",
    }))
    if number == 32:
        (contents / "Resources").mkdir()
        (contents / "Resources/random").write_bytes(os.urandom(5 * 1024 * 1024))
    sign = ("codesign", "--force", "--sign", identity, "--timestamp=none")
    run(*sign, "--identifier", "app.shenzhen.szchat.helper", helper)
    run(*sign, bundle)
    return bundle


ranges = []
mirror_ranges = []
unexpected = []


class InterruptOnce(GitHubHandler):
    def do_GET(self):
        name = self.path.rsplit("/", 1)[-1]
        tagged = self.server.release_path + "/download/"
        if self.headers.get("Cookie") or self.headers.get("Authorization"):
            unexpected.append("credentials")
        if self.path.startswith("/blocked/"):
            return self.empty(403)
        if self.path.startswith("/portal/"):
            self.send_head(200, {"Content-Length": 6})
            self.wfile.write(b"<html>")
            return
        if self.path.startswith("/mirror-redirect/"):
            return self.empty(302, Location=tagged + "forbidden/" + name)
        if self.path.startswith(tagged + "forbidden/"):
            unexpected.append("relay redirect")
            return self.empty(403)
        if self.path.startswith(("/partial/", "/mirror/")):
            if self.path.startswith("/mirror/") and self.path not in (
                "/mirror/latest/SZChat-macos-arm64.json", "/mirror/builds/32/SZChat-macos-arm64.zip"
            ):
                unexpected.append("mirror URL")
                return self.empty(404)
            if name.endswith(".zip"):
                offset = self.headers.get("Range")
                mirror_ranges.append((self.path.split("/")[1], offset))
                if self.path.startswith("/partial/") and offset.startswith("bytes=4194304-"):
                    return self.empty(503)
            self.path = "/_github_asset/release-32/" + name
            return super().do_GET()
        if self.path.startswith("/changed-tag/"):
            return self.empty(302, Location=tagged + "redirect/" + name)
        if self.path.startswith(tagged + "redirect/"):
            return self.empty(302, Location=tagged + "release-32/" + name)
        if self.path.endswith(".zip") and "/latest/" in self.path:
            return self.empty(404)
        if self.path.startswith("/_github_asset/") and self.path.endswith(".zip"):
            ranges.append(self.headers.get("Range"))
            if len(ranges) == 2:
                return self.empty(503)
            if len(ranges) in (4, 8, 9):
                return self.empty(416)
            if len(ranges) == 6:
                return self.empty(206, **{"Content-Range": "bytes 7-9/12"})
        return super().do_GET()


with tempfile.TemporaryDirectory(prefix="szchat-mac-update-") as tmp:
    root = Path(tmp).resolve()
    source = root / "launch.c"
    source.write_text("#include <unistd.h>\nint main(void) {sleep(4); return 0;}\n")
    wait()
    run("xcrun", "clang", source, "-o", root / "executable")
    wait()
    run("xcrun", "swiftc", "-swift-version", "5", "-D", "SZCHAT_UPDATE_TESTS", "-g", *sorted(Path("SZChat").glob("MacUpdate*.swift")),
        "SZChat/tests/UpdateTests.swift", "-o", root / "test")
    identity = deploy["signing_identity"](run("security", "find-identity", "-v", "-p", "codesigning"),
                                          os.environ.get("SZCHAT_SIGN_IDENTITY"))
    fixture(root / "installed", 31)
    candidate = fixture(root / "next", 32)
    run("ditto", "-c", "-k", "--keepParent", candidate, root / "32.zip")
    key = root / "temporary.pem"
    run("openssl", "ecparam", "-name", "prime256v1", "-param_enc", "named_curve", "-genkey", "-noout", "-out", key)
    run("openssl", "pkey", "-in", key, "-pubout", "-outform", "DER", "-out", root / "public.der")
    run(sys.executable, "-B", feed / "package_release.py", "--key", key, "--stage", root / "feed/release-32",
        "--platform", "macos-arm64", "--artifact", root / "32.zip", "--version", "0.5", "--build", "32")
    with GitHubServer(("127.0.0.1", 0), root / "feed", latest="release-32", handler=InterruptOnce) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        base = f"http://127.0.0.1:{server.server_port}/casimir-engineering/sz-chat/releases/latest/download/"
        try:
            sp.run([root / "test", root, base], timeout=60, check=True)
            assert len(ranges) == 9 and ranges[1] == ranges[2] and ranges[2].startswith("bytes=4194304-"), ranges
            assert ranges[3:] == ["bytes=4-4194307", None] * 3, ranges
            assert not unexpected, unexpected
            assert [root for root, _ in mirror_ranges[:3]] == ["partial", "partial", "mirror"], mirror_ranges
            assert mirror_ranges[1][1] == mirror_ranges[2][1] and mirror_ranges[1][1].startswith("bytes=4194304-")
            assert mirror_ranges[3][1].startswith("bytes=4-") and mirror_ranges[5][1].startswith("bytes=0-")
        finally:
            server.shutdown()
