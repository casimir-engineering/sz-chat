"""Does taking a notification back while its banner is up harm the next one, of any program?

banner.py remove|hide                       PowerShell's own notification, without SZ Chat
banner.py ours <installer> <helper> <folder>  SZ Chat's, taken back because its chat is opened"""

import os
import pathlib
import secrets
import subprocess
import sys
import time

from _ctypes import COMError
from pywinauto import keyboard

import screen
from screen import click, shot
from toast import another, answer, press

mode = sys.argv[1]
WAITS = (0.3, 0.6, 1, 1.5, 2, 3, 4, 4.7, 5, 5.3, 6, 7)


def next_one(label, count=[0]):
    count[0] += 1
    text = f"Milk or sugar {count[0]}?"
    for go in (1, 2, 3):
        try:
            another(text)
            toast, took = answer("another", text, "Milk")
            press(toast, "Send" if took else "Move this notification")
            print(f"RESULT {label}: the next notification took it at click {took or 'none'}" + (f" (try {go})" if go > 1 else ""), flush=True)
            time.sleep(2)
            return
        except (COMError, TimeoutError, StopIteration, IndexError) as error:
            shot("none")
            print(f"RESULT {label}: the next notification: {type(error).__name__} (try {go})", flush=True)
        text += "!"


if mode != "ours":
    for turn in (1, 2):
        for wait in WAITS:
            text = f"Taken back {turn} {wait}"
            another(text, f"""
$t.Tag = 'a'; $t.Group = 'b'; $n.Show($t); Start-Sleep -Milliseconds {int(wait * 1000)}
""" + ("[Windows.UI.Notifications.ToastNotificationManager]::History.Remove('a', 'b', $id)" if mode == "remove" else "$n.Hide($t)"))
            time.sleep(1)
            next_one(f"{mode} after {wait} s")
else:
    from peer import Peer
    new, helper, work = (pathlib.Path(a).resolve() for a in sys.argv[2:5])
    app = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat" / "SZ Chat.exe"
    print("installed", subprocess.run([str(new), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode, flush=True)
    subprocess.Popen([str(app)])
    screen.window(60)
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
    time.sleep(5)
    click("closeAdd")
    screen.chat("Bo Lindgren")
    for turn in (1, 2):
        for wait in WAITS:
            if screen.windows():
                screen.window().close()
            time.sleep(2 if wait == WAITS[0] and turn == 1 else 1)
            text = f"Taken back {turn} {wait}"
            bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text=text)
            until = time.monotonic() + 20
            while not any(text in n for n in screen.notices()) and time.monotonic() < until:
                time.sleep(0.1)
            time.sleep(wait)
            subprocess.Popen([str(app)])
            screen.window(30)
            time.sleep(2)
            left = any(text in n for n in screen.notices())
            screen.window().close()
            time.sleep(1)
            next_one(f"ours after {wait} s, taken back: {not left}")
    bo.stop()
