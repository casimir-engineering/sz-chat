"""An older version over the running app, a spoilt update that must be refused, then a good one."""

import os
import pathlib
import shutil
import subprocess
import sys
import time

from pywinauto import keyboard

import screen
from screen import click, find, shot

trial = pathlib.Path(sys.argv[1]).resolve()
old, new = sorted(p.name for p in trial.iterdir() if p.name.isdigit())
home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat"


def version():
    return subprocess.run(["powershell", "-NoProfile", "-Command", "(Get-Item $env:EXE).VersionInfo.FileVersion"],
                          env=dict(os.environ, EXE=str(home / "SZ Chat.exe")), capture_output=True, text=True).stdout.strip()


def serve(folder):
    return subprocess.Popen([sys.executable, str(pathlib.Path(__file__).parent.parent / "trial.py"), "serve", str(folder)],
                            stdout=subprocess.DEVNULL, stderr=open("shots/feed.txt", "a"))


def label():
    return find("appUpdate").element_info.name


def until(words, seconds):
    end = time.monotonic() + seconds
    seen = []
    while time.monotonic() < end:
        now = label()
        if now not in seen:
            seen.append(now)
        if any(w in now for w in words):
            break
        time.sleep(0.2)
    print("button said:", seen, flush=True)
    return seen[-1]


print("before", version())
screen.window().set_focus()
click("menu")
click("appUpdate")
print("the real feed, which has no Windows version yet:", until(["Retry", "Restart", "Up to date"], 90))
shot("real-feed")
click("closeProfile")
began = time.monotonic()
code = subprocess.run([str(trial / old / "SZChat-windows-x64.exe"), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/LOG=shots/setup-over.txt"]).returncode
print("installed over the running app:", code, round(time.monotonic() - began, 1), "s", version(), flush=True)

bad = trial.parent / "bad"
shutil.copytree(trial, bad)
package = bad / new / "SZChat-windows-x64.exe"
data = bytearray(package.read_bytes())
data[len(data) // 2] ^= 1
package.write_bytes(data)
for change in bad.glob("*.zst"):
    data = bytearray(change.read_bytes())
    data[len(data) // 2] ^= 1
    change.write_bytes(data)
feed = serve(bad)
subprocess.Popen([str(home / "SZ Chat.exe")])
screen.window()
time.sleep(4)
click("menu")
until(["Retry", "Restart"], 60)
shot("spoilt")
feed.kill()
feed.wait()
feed = serve(trial)
time.sleep(1)
click("closeProfile")
screen.chat("Bo Lindgren")
click("composer")
keyboard.send_keys("Not sent yet", with_spaces=True)
click("menu")
click("appUpdate")
print("then", until(["Retry", "Restart"], 60))
shot("ready")
click("appUpdate")
time.sleep(1)
shot("asked")
buttons = [w for w in screen.window().descendants(control_type="Button") if w.element_info.name == "Restart"]
print("restart buttons", len(buttons))
began = time.monotonic()
buttons[-1].click_input()
time.sleep(4)
end = time.monotonic() + 60
while time.monotonic() < end and not (version().endswith("." + new) and screen.windows()):
    time.sleep(0.5)
print("updated in", round(time.monotonic() - began, 1), "s to", version(), flush=True)
time.sleep(5)
screen.chat("Bo Lindgren")
time.sleep(1)
shot("updated")
click("menu")
print("now", label())
feed.kill()
