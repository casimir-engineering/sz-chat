"""The published version with a chat in a folder, then the new installer over it while it runs.

over.py <published installer> <new installer> <helper> <folder>"""

import os
import pathlib
import secrets
import subprocess
import sys
import time

from pywinauto import keyboard

import screen
from peer import Peer
from screen import click, find, shot, typed

old, new, helper, work = (pathlib.Path(a).resolve() for a in sys.argv[1:5])
home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat"


def version():
    return subprocess.run(["powershell", "-NoProfile", "-Command", "(Get-Item $env:EXE).VersionInfo.FileVersion"],
                          env=dict(os.environ, EXE=str(home / "SZ Chat.exe")), capture_output=True, text=True).stdout.strip()


def paste(text):
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value $env:CLIP"], env=dict(os.environ, CLIP=text), check=True)
    keyboard.send_keys("^v")
    time.sleep(0.5)


def listed():
    """The rows of the chat list, by their text."""
    edge = screen.window().element_info.rectangle.left
    return [w.element_info.name for w in screen.window().descendants(control_type="Button")
            if w.is_visible() and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200]


print("installed", subprocess.run([str(old), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode, version(), flush=True)
subprocess.Popen([str(home / "SZ Chat.exe")], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
screen.window()
dora = Peer(helper, work, "dora")
dora.ask("set_name", name="Dora Quist")
box = dora.sub("list")
time.sleep(15)
click("addFriends", seconds=60)
click("friendsId")
paste(dora.friends_id())
keyboard.send_keys("{ENTER}")
time.sleep(2)
shot("over-asked")
asking = lambda d: [r for r in d.get("rows", []) + d.get("requests", []) for a in r.get("actions", []) if a.get("action") == "accept_request"]
chat = asking(dora.wait(box, asking, 120))[0]["conversation_id"]
dora.ask("accept_request", conversation_id=chat)
time.sleep(4)
click("closeAdd")
dora.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="Written before the update")
screen.chat("Dora Quist")
find(text="Written before the update", seconds=60)
click("manageFolders")
click("folderName")
typed("Work")
click(text="Dora Quist", kind="ListItem")
keyboard.send_keys("{SPACE}")
time.sleep(0.5)
shot("old-folder")
click("saveFolder")
time.sleep(2)
shot("old")
print("list before:", listed(), flush=True)

began = time.monotonic()
code = subprocess.run([str(new), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]).returncode
subprocess.Popen([str(home / "SZ Chat.exe")], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
end = time.monotonic() + 60
while time.monotonic() < end and not screen.windows():
    time.sleep(0.3)
print("updated:", code, round(time.monotonic() - began, 1), "s", version(), "window back:", bool(screen.windows()), flush=True)
time.sleep(8)
shot("over")
print("list after:", listed(), flush=True)
dora.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="Written after the update")
time.sleep(6)
shot("folder-row")
print("list with a new message:", listed(), flush=True)
click(text="Work", kind="Button")
time.sleep(1)
print("in the folder:", listed(), flush=True)
screen.chat("Dora Quist")
for text in ("Written before the update", "Written after the update"):
    find(text=text, seconds=120)
shot("in-folder")
print("both messages are there", flush=True)
click("closeFolder")
time.sleep(1)
print("back in the list:", listed(), flush=True)
dora.stop()
