#!/usr/bin/env python3
"""Build, sign and check the private iPhone build. With --publish, also release it.

  release-ios.py                             build and pack CURRENT_PROJECT_VERSION; nothing leaves this Mac
  release-ios.py --publish TAG --notes FILE  the same if needed, then a GitHub release with the current Android and
                                             Mac files carried forward, then wait for both mirrors

A packed build is kept in ~/.sz-chat-adhoc/releases/BUILD and never remade: raise CURRENT_PROJECT_VERSION for a change.
To ship together with new Android or Mac builds, add the two files from that folder to their release instead.
"""
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

import ios_adhoc as ios
import mirror
from package_release import verify as verify_public
from protocol import EXTENSIONS, MAX_MANIFEST, OPTIONAL

ROOT = Path(__file__).resolve().parents[1]
REPO = "casimir-engineering/sz-chat"
PRIVATE = Path.home() / ".sz-chat-adhoc"
SECRETS = PRIVATE / "access", PRIVATE / "package.key"
KEY = Path.home() / "Library/Application Support/SZChat/ReleaseSigning/update-p256.pem"
IPA = ROOT / "ios/Friends/DerivedData/AdHoc/SZChat-adhoc.ipa"


def gh(*args):
    return subprocess.run(["gh", *map(str, args), "-R", REPO], check=True, stdout=subprocess.PIPE).stdout


def live():
    """The iPhone build GitHub offers now, or None before the first one."""
    with tempfile.TemporaryDirectory() as tmp:
        try:
            mirror.fetch(ios.MANIFEST, Path(tmp) / "m", MAX_MANIFEST)
        except urllib.error.HTTPError as error:
            ios.require(error.code == 404, "GitHub did not answer")
            return None
        return ios.unseal((Path(tmp) / "m").read_bytes())[0]


def packed():
    """One at a time: all use the same build folder."""
    (PRIVATE / "releases").mkdir(parents=True, exist_ok=True)
    with (PRIVATE / "releases/.lock").open("a") as held:
        fcntl.flock(held, fcntl.LOCK_EX)
        return pack()


def pack():
    number = int(re.search(r'CURRENT_PROJECT_VERSION: "(\d+)"', (ROOT / "ios/Friends/project.yml").read_text())[1])
    stage = PRIVATE / "releases" / str(number)
    if (stage / ios.MANIFEST).exists():
        print("Already packed:", stage)
    else:
        old = live()
        ios.require(not old or number > old["build"], f"raise CURRENT_PROJECT_VERSION in ios/Friends/project.yml above {old and old['build']}")
        subprocess.run([sys.executable, "-B", str(ROOT / "ios/Friends/adhoc.py"), "--access-file", str(SECRETS[0]),
                        "--push", "on", "--broadcast", "on"], check=True)
        stage.mkdir(parents=True, exist_ok=True)
        ios.pack(IPA, KEY, stage, *SECRETS)
    made = ios.verify(stage, *SECRETS)
    ios.require(made["build"] == number, "the packed build has another number")
    print(f"iPhone build {number} is signed, encrypted and checked. It can be installed until",
          time.strftime("%Y-%m-%d", time.gmtime(made["expires"])))
    return stage, made


def publish(stage, made, tag, notes):
    old = live()
    ios.require(not old or made["build"] > old["build"], "GitHub already has this iPhone build or a newer one")
    with tempfile.TemporaryDirectory() as tmp:
        carried = Path(tmp)
        present = {a["name"] for a in json.loads(gh("release", "view", "--json", "assets"))["assets"]}
        ios.require(("SZChat-linux-x64.json" in present) == ("SZChat-linux-x64.AppImage" in present),
                    "the previous Linux release lacks its manifest or AppImage")
        platforms = [p for p in EXTENSIONS if p not in OPTIONAL or f"SZChat-{p}.json" in present]
        for platform in platforms:
            for name in (f"SZChat-{platform}.json", f"SZChat-{platform}.{EXTENSIONS[platform]}"):
                gh("release", "download", "--pattern", name, "--dir", carried)
        builds = {platform: verify_public(carried, mirror.KEY, platform)["build"] for platform in platforms}
        optional = "".join(f", {label} {builds[platform]}"
                           for platform, label in (("windows-x64", "Windows"), ("linux-x64", "Linux"))
                           if platform in builds)
        files = sorted(carried.iterdir()) + [stage / ios.MANIFEST, stage / ios.ASSET]
        title = f"SZ Chat {'.'.join(made['version'].split('.')[:2])} preview · Android {builds['android-arm64']}, Mac {builds['macos-arm64']}{optional} and iPhone {made['build']}"
        gh("release", "create", tag, *files, "--draft", "--title", title, "--notes-file", notes, "--target", "main")
        there = {a["name"]: a["digest"] for a in json.loads(gh("release", "view", tag, "--json", "assets"))["assets"]}
        here = {f.name: "sha256:" + hashlib.sha256(f.read_bytes()).hexdigest() for f in files}
        ios.require(there == here, f"GitHub's copies differ; the release {tag} was left as a draft")
    gh("release", "edit", tag, "--draft=false", "--latest")
    print("Released:", title)


def answer(url, method="GET"):
    try:
        with urllib.request.urlopen(urllib.request.Request(url, method=method), timeout=20) as got:
            return got.read(MAX_MANIFEST)
    except OSError:
        return None


def wait(stage, made):
    """Both mirrors look every 15 minutes."""
    envelope, access = (stage / ios.MANIFEST).read_bytes(), ios.credentials(*SECRETS)[0]
    waiting = set(ios.ORIGINS)
    print("Waiting for both mirrors, up to 25 minutes", flush=True)
    for _ in range(50):
        for origin in sorted(waiting):
            if (answer(f"{origin}/sz-chat/ios/latest/{ios.MANIFEST}") == envelope
                    and answer(ios.url(origin, access, made) + "index.html", "HEAD") is not None):
                print("Ready on", origin, flush=True)
                waiting.discard(origin)
        if not waiting:
            break
        time.sleep(30)
    invite = PRIVATE / f"invite-{made['build']}.txt"
    if not invite.exists():
        ios.verify(stage, *SECRETS, output=invite)
    print("Private links for a first installation (one per mirror, do not post them):", invite)
    ios.require(not waiting, "not ready yet: " + ", ".join(sorted(waiting)))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--publish", metavar="TAG", help="a new tag, such as v0.5.0-preview.6")
    parser.add_argument("--notes", type=Path, help="release notes in Markdown, for the people who use the app")
    args = parser.parse_args()
    if bool(args.publish) != bool(args.notes) or args.notes and not args.notes.is_file():
        parser.error("--publish and --notes FILE go together")
    ios.credentials(*SECRETS)
    stage, made = packed()
    if args.publish:
        publish(stage, made, args.publish, args.notes)
        wait(stage, made)
    else:
        print("Nothing was published. The two files for GitHub are in", stage)


if __name__ == "__main__":
    os.umask(0o077)
    try:
        main()
    except ios.Refused as error:
        sys.exit(f"Stopped: {error}")
    except subprocess.CalledProcessError as error:
        sys.exit("Stopped: " + Path(str(error.cmd[0])).name + " failed (see above).")
    except Exception as error:
        # Other messages could hold a private path or link.
        sys.exit(f"Stopped: {type(error).__name__}")
