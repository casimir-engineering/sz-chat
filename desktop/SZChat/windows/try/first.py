"""Installs SZ Chat, opens it and has a look."""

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
