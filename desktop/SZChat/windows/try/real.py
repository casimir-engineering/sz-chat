"""The published update, as a person gets it: an older published version finds it, downloads it and restarts.

real.py <older published installer> <helper> <folder> <build expected>"""

import os
import pathlib
import secrets
import subprocess
import sys
import time

from pywinauto import keyboard

import screen
from peer import Peer
from screen import click, find, shot

old, helper, work = (pathlib.Path(a).resolve() for a in sys.argv[1:4])
new = sys.argv[4]
home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat"


def version():
    return subprocess.run(["powershell", "-NoProfile", "-Command", "(Get-Item $env:EXE).VersionInfo.FileVersion"],
                          env=dict(os.environ, EXE=str(home / "SZ Chat.exe")), capture_output=True, text=True).stdout.strip()


print("installed", subprocess.run([str(old), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode, version(), flush=True)
subprocess.Popen([str(home / "SZ Chat.exe")])
screen.window()
time.sleep(15)
dora = Peer(helper, work, "dora")
dora.ask("set_name", name="Dora Quist")
dora.ask("set_picture", picture=screen.choice(screen.photo((40, 150, 60), (150, 60, 200))))
box = dora.sub("list")
click("addFriends")
click("friendsId")
subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value $env:CLIP"], env=dict(os.environ, CLIP=dora.friends_id()), check=True)
keyboard.send_keys("^v{ENTER}")
asking = lambda d: [r for r in d.get("rows", []) + d.get("requests", []) for a in r.get("actions", []) if a.get("action") == "accept_request"]
chat = asking(dora.wait(box, asking, 120))[0]["conversation_id"]
dora.ask("accept_request", conversation_id=chat)
time.sleep(4)
click("closeAdd")
dora.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="Written before the update")
screen.chat("Dora Quist")
find(text="Written before the update", seconds=60)
print("friend's photo before:", screen.shows((40, 150, 60), (150, 60, 200), seconds=5), flush=True)
click("menu")
seen, began = [], time.monotonic()
while time.monotonic() - began < 240:
    now = find("appUpdate").element_info.name
    if now not in seen:
        seen.append(now)
        print(f"[{time.monotonic() - began:5.1f}] button: {now}", flush=True)
        if now.startswith(("Check", "Retry", "Up to date")) and now != "Checking…":
            click("appUpdate")
    if "Restart" in now:
        break
    time.sleep(0.2)
shot("ready")
click("appUpdate")
time.sleep(1)
shot("asked")
began = time.monotonic()
[w for w in screen.window().descendants(control_type="Button") if w.element_info.name == "Restart"][-1].click_input()
time.sleep(4)
while time.monotonic() - began < 90 and not (version().endswith("." + new) and screen.windows()):
    time.sleep(0.5)
print("RESULT updated to", version(), "in", round(time.monotonic() - began, 1), "s, window back:", bool(screen.windows()), flush=True)
began = time.monotonic()
print("RESULT friend's photo after:", screen.shows((40, 150, 60), (150, 60, 200), seconds=150), round(time.monotonic() - began), "s", flush=True)
screen.chat("Dora Quist")
find(text="Written before the update", seconds=30)
dora.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="Written after the update")
find(text="Written after the update", seconds=150)
print("RESULT both messages are there", flush=True)
shot("after")
click("menu")
click("appUpdate")
time.sleep(8)
print("RESULT button now:", find("appUpdate").element_info.name)
shot("now")
