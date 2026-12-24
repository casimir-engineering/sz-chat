"""Ada makes a group in the window and gives it a picture from a file, wider than high.

own.py <installer> <helper> <folder>"""

import json
import os
import pathlib
import subprocess
import sys
import time

from pywinauto import keyboard

import screen
from peer import Peer
from screen import click, find, shot, typed

setup, helper, work = (pathlib.Path(a).resolve() for a in sys.argv[1:4])
work.mkdir(parents=True, exist_ok=True)


def paste(text):
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value $env:CLIP"], env=dict(os.environ, CLIP=text), check=True)
    keyboard.send_keys("^v")
    time.sleep(0.5)


print("installed", subprocess.run([str(setup), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode)
subprocess.Popen([os.path.join(os.environ["LOCALAPPDATA"], "Programs", "SZ Chat", "SZ Chat.exe")])
screen.window()
time.sleep(15)
click("addFriends")
asking = lambda d: [r for r in d.get("rows", []) + d.get("requests", []) for a in r.get("actions", []) if a.get("action") == "accept_request"]
peers = []
for name in ("Bo", "Cy"):
    peer = Peer(helper, work, name.lower())
    peer.ask("set_name", name=name + " Lindgren")
    peer.box, peer.groups = peer.sub("list"), peer.sub("groups")
    click("friendsId")
    keyboard.send_keys("^a")
    paste(peer.friends_id())
    keyboard.send_keys("{ENTER}")
    peer.ask("accept_request", conversation_id=asking(peer.wait(peer.box, asking, 120))[0]["conversation_id"])
    peers.append(peer)
    time.sleep(4)
click("closeAdd")
time.sleep(8)
colors = (200, 20, 120), (20, 170, 160)
file = work / "wide.png"
screen.photo(*colors, wide=600).save(file)
click("newGroup")
click("groupName")
typed("Harbour")
for name in ("Bo Lindgren", "Cy Lindgren"):
    click(text=name, kind="ListItem")
    keyboard.send_keys("{SPACE}")
click("create_group")
time.sleep(3)
shot("made")
click("members")
click("groupPicture")
time.sleep(2)
paste(str(file))
shot("file")
keyboard.send_keys("{ENTER}")
time.sleep(3)
shot("chosen")
click("renameGroup")
keyboard.send_keys("^a")
typed("Harbour walk")
click("saveGroupName")
time.sleep(1)
keyboard.send_keys("{ESC}")
print("RESULT its picture is on the screen:", screen.shows(*colors, seconds=20))
shot("own-group")
bo = peers[0]
row = lambda d: [g for g in d.get("groups", []) if "Harbour" in g.get("title", "")]
group = row(bo.wait(bo.groups, row, 60))[0]
bo.ask("accept_group", group_id=group["group_id"])
there = lambda d: [g for g in row(d) if g["title"] == "Harbour walk" and (g.get("avatar") or {}).get("kind") == "image"]
try:
    print("RESULT Bo has name and picture:", json.dumps(there(bo.wait(bo.groups, there, 60))[0].get("avatar"))[:200])
finally:
    shot("end")
