"""Installs SZ Chat, opens it and has a look."""

import hashlib
import os
import pathlib
import subprocess
import sys
import time

import screen

setup = pathlib.Path(sys.argv[1]).resolve()
began = time.monotonic()
print("installer:", subprocess.run([str(setup), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/LOG=setup.log"]).returncode,
      round(time.monotonic() - began, 1), "s")
home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat"
print(sorted(str(p.relative_to(home)) for p in home.rglob("*") if p.is_file()))
print(sum(p.stat().st_size for p in home.rglob("*") if p.is_file()) // 1_000_000, "MB installed")
began = time.monotonic()
subprocess.Popen([str(home / "SZ Chat.exe")], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
screen.window()
print("window after", round(time.monotonic() - began, 1), "s")
for wait in (1, 4, 10):
    time.sleep(wait)
    screen.shot("start")
print(screen.tree())
print(subprocess.run(["tasklist", "/fi", "imagename eq szchat-helper.exe"], capture_output=True, text=True).stdout)


# What was installed: looks for updates in the right places with the right key, and holds nothing of the trial build.
release = pathlib.Path(__file__).resolve().parents[4] / "updates" / "release-public.pem"
key = "".join(line for line in release.read_text().splitlines() if "-----" not in line)
trial = pathlib.Path("out/trial/public.txt").read_text().strip()
data = b"".join(p.read_bytes() for p in (pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat").glob("*.exe"))
holds = lambda text: text.encode() in data or text.encode("utf-16-le") in data
for text in (key, "https://github.com/casimir-engineering/sz-chat/releases/latest/download/", "https://friends.meerkat.orgabots.com/sz-chat/",
             "https://friends-iroh.numberslabs.com/sz-chat/"):
    print("in it:" if holds(text) else "MISSING:", text[:80])
for text in (trial, "127.0.0.1:8471", "SZCHAT_UPDATE_TEST", "SZCHAT_FEEDBACK_HOST", "SZCHAT_FEEDBACK_KEY"):
    print("NOT WANTED:" if holds(text) else "not in it:", text[:30])
print("sha256", hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
