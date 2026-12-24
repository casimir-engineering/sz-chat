"""A locked computer: does the chat in front still count as seen? Comes last, since nobody can unlock it.

lock.py <installer> <helper> <folder>"""

import ctypes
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

installer, helper, work = (pathlib.Path(a).resolve() for a in sys.argv[1:4])
user32 = ctypes.windll.user32


def say(*words):
    print("RESULT", *words, flush=True)


def front():
    window = user32.GetForegroundWindow()
    text = ctypes.create_unicode_buffer(200)
    user32.GetWindowTextW(window, text, 200)
    desk = user32.OpenInputDesktop(0, False, 1)
    return f"window in front: {window} {text.value!r}, desktop open to programs: {bool(desk)}"


def notices():
    """The texts of the notifications that Windows keeps for SZ Chat."""
    script = """[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.UI.Notifications.ToastNotificationManager]::History.GetHistory('Shenzhen.SZChat') | ForEach-Object { $_.Content.InnerText }"""
    done = subprocess.run(["powershell", "-NoProfile", "-Command", script], capture_output=True, text=True)
    return done.stdout.split("\n")[:-1] or done.stderr[:300]


print("installed", subprocess.run([str(installer), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode)
subprocess.Popen([str(pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat" / "SZ Chat.exe")])
screen.window()
time.sleep(12)
bo = Peer(helper, work, "bo")
bo.ask("set_name", name="Bo Lindgren")
box = bo.sub("list")
click("addFriends")
click("friendsId")
subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value $env:CLIP"], env=dict(os.environ, CLIP=bo.friends_id()), check=True)
keyboard.send_keys("^v{ENTER}")
asking = lambda d: [r for r in d.get("rows", []) + d.get("requests", []) for a in r.get("actions", []) if a.get("action") == "accept_request"]
chat = asking(bo.wait(box, asking, 120))[0]["conversation_id"]
bo.ask("accept_request", conversation_id=chat)
time.sleep(4)
click("closeAdd")
screen.chat("Bo Lindgren")
find(text="Online", seconds=120)
bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="While the screen is open")
time.sleep(8)
shot("open")
say("open:", front(), "notifications:", notices())
say("locked:", user32.LockWorkStation())
time.sleep(5)
say(front())
bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="While the screen is locked")
time.sleep(8)
say("locked, after a message: notifications:", notices())
bo.stop()
