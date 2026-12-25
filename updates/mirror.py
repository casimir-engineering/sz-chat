#!/usr/bin/env python3
"""Pull public SZ Chat releases from GitHub into an unprivileged static mirror."""
import argparse
import fcntl
from http.client import HTTPException
import os
from pathlib import Path
import shutil
import tempfile
from urllib.error import HTTPError
from urllib.parse import urlsplit
from urllib.request import build_opener, HTTPRedirectHandler, Request

from package_release import check_public_key, verified_manifest, fingerprint
from protocol import EXTENSIONS, MAX_MANIFEST, MAX_ARTIFACT, OPTIONAL, delta_name

ROOT = "https://github.com/casimir-engineering/sz-chat/releases/"
KEY = Path(__file__).with_name("release-public.pem")


class ReleaseRedirects(HTTPRedirectHandler):
    max_redirections = 4

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        target = urlsplit(newurl)
        if (target.scheme != "https" or target.fragment or
                (not newurl.startswith(ROOT + "download/") and
                 target.netloc not in ("release-assets.githubusercontent.com", "objects.githubusercontent.com"))):
            raise ValueError("unexpected release redirect")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def fetch(name, path, limit):
    req = Request(ROOT + "latest/download/" + name, headers={"Cache-Control": "no-cache", "Accept-Encoding": "identity"})
    with build_opener(ReleaseRedirects()).open(req, timeout=45) as source, path.open("xb") as target:
        if source.status != 200:
            raise ValueError("unexpected response")
        while True:
            block = source.read(128 * 1024)
            if not block:
                break
            if target.tell() + len(block) > limit:
                raise ValueError("release exceeds signed length")
            target.write(block)


def pull(root, key=KEY, download=fetch):
    check_public_key(key)
    root.mkdir(exist_ok=True)
    with (root / ".pull").open("a") as lock, tempfile.TemporaryDirectory(dir=root) as directory:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        stage = Path(directory)
        builds = root / "builds"
        builds.mkdir(exist_ok=True)
        for platform, suffix in EXTENSIONS.items():
            prefix = "SZChat-" + platform
            manifest = prefix + ".json"
            asset = prefix + "." + suffix
            try:
                download(manifest, stage / manifest, MAX_MANIFEST)
            except HTTPError as error:
                if error.code != 404 or platform not in OPTIONAL:
                    raise
                # What was released before stays. The other platforms go on.
                if (root / "latest" / manifest).exists():
                    shutil.copyfile(root / "latest" / manifest, stage / manifest)
                    (stage / manifest).chmod(0o644)
                print("Not in this release:", platform, flush=True)
                continue
            release, _ = verified_manifest(stage / manifest, platform, key)
            build = release["build"]
            previous = root / "latest" / manifest
            if previous.exists():
                old, _ = verified_manifest(previous, platform, key)
                if build < old["build"] or (build == old["build"] and old["sha256"] != release["sha256"]):
                    raise ValueError("refusing rollback or reissued build")
            target = builds / str(build) / asset
            expected = (release["size"], release["sha256"])
            if not target.is_file() or fingerprint(target) != expected:
                download(asset, stage / asset, min(release["size"], MAX_ARTIFACT))
                if fingerprint(stage / asset) != expected:
                    raise ValueError("release does not match signed manifest")
                target.parent.mkdir(exist_ok=True)
                (stage / asset).chmod(0o644)
                os.replace(stage / asset, target)
            for delta in release.get("deltas", []):
                # Here before the manifest names them. Without one of them, the apps take the whole package.
                name = delta_name(platform, delta["from"])
                expected = (delta["size"], delta["sha256"])
                target = builds / str(build) / name
                try:
                    if not target.is_file() or fingerprint(target) != expected:
                        download(name, stage / name, delta["size"])
                        if fingerprint(stage / name) != expected:
                            raise ValueError("difference does not match signed manifest")
                        (stage / name).chmod(0o644)
                        os.replace(stage / name, target)
                except (OSError, ValueError, HTTPException) as error:
                    (stage / name).unlink(missing_ok=True)
                    print("Without", name + ":", error, flush=True)
            (stage / manifest).chmod(0o644)
            print("Verified", platform, build, flush=True)
        # Only a completely verified pair can advance latest. Keep the
        # previous generation available to concurrent readers and retries.
        stage.chmod(0o755)
        generation = "feed-" + os.urandom(10).hex()
        link = root / ".next"
        link.unlink(missing_ok=True)
        link.symlink_to(generation)
        os.replace(stage, root / generation)
        os.replace(link, root / "latest")
        for old in sorted(root.glob("feed-*"), key=lambda p: p.stat().st_mtime, reverse=True)[3:]:
            shutil.rmtree(old)
        for platform, suffix in EXTENSIONS.items():
            files = [p for p in builds.glob("*/SZChat-" + platform + "." + suffix) if p.parent.name.isdigit()]
            for old in sorted(files, key=lambda p: int(p.parent.name), reverse=True)[3:]:
                old.unlink()
                for delta in old.parent.glob("SZChat-" + platform + "-from-*.zst"):
                    delta.unlink()
                if not any(old.parent.iterdir()):
                    old.parent.rmdir()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    pull(parser.parse_args().root)
