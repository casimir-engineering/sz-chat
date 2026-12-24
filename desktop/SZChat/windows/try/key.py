"""A friend's key changes: the warning, the new code, a wrong one, and the right one. Starts from the published version.

key.py <published installer> <new installer> <helper> <folder> [shown]

With "shown", Ada's profile is put into the state it has once another key was noticed: only what follows is tried."""

import os
import pathlib
import queue
import re
import secrets
import shutil
import sqlite3
import subprocess
import sys
import time

from pywinauto import keyboard, mouse

import screen
from peer import Peer
from screen import click, find, shot

old, new, helper, work = (pathlib.Path(a).resolve() for a in sys.argv[1:5])
home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat"
began = time.monotonic()
shown_only = sys.argv[5:] == ["shown"]


def say(*words):
    print(f"RESULT [{time.monotonic() - began:5.1f}]", *words, flush=True)


def digits(text):
    return re.sub(r"\D", "", text or "")


def version():
    return subprocess.run(["powershell", "-NoProfile", "-Command", "(Get-Item $env:EXE).VersionInfo.FileVersion"],
                          env=dict(os.environ, EXE=str(home / "SZ Chat.exe")), capture_output=True, text=True).stdout.strip()


def paste(text):
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value $env:CLIP"], env=dict(os.environ, CLIP=text), check=True)
    keyboard.send_keys("^v")
    time.sleep(0.5)


def start():
    subprocess.Popen([str(home / "SZ Chat.exe")], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    screen.window(60)


def words():
    return [w.element_info.name for w in find("friendInfo").descendants() if w.element_info.name]


def page():
    rows = [w.element_info.rectangle for w in screen.window().descendants(control_type="Button")
            if (w.element_info.name or "").startswith("Bo Lindgren") and w.is_visible()]
    row = min(rows, key=lambda r: r.left)
    mouse.click("left", (row.left + 40, (row.top + row.bottom) // 2))
    find("friendInfo")
    time.sleep(1.5)


class Guest(Peer):
    """A second program at Ada's own helper."""
    def __init__(self, address):
        self.name, self.count, self.views, self.frames, self.alerts, self.process = "ada", 0, {}, queue.Queue(), [], None
        self.connect(address)


def another_key_known():
    """Ada knows another key for Bo than the real one: Bo's own then arrives as a changed one. Her program is stopped."""
    for name in ("SZ Chat.exe", "szchat-helper.exe"):
        subprocess.run(["taskkill", "/F", "/IM", name], capture_output=True)
    time.sleep(2)
    found = [p for root in ("LOCALAPPDATA", "APPDATA") for p in pathlib.Path(os.environ[root]).glob("SZChat/**/friends.sqlite")]
    base = sqlite3.connect(found[0])
    print("friends changed:", base.execute("UPDATE friends SET pending_static_pk = CASE WHEN ? THEN static_pk END, "
          "key_change_pending = ?, static_pk = randomblob(32)", (shown_only, shown_only)).rowcount, flush=True)
    if shown_only:
        base.execute("UPDATE friends SET verified = 0, verified_at = NULL, auto_accept = 0")
        base.execute("CREATE TABLE IF NOT EXISTS friend_keys(conversation_id TEXT PRIMARY KEY NOT NULL REFERENCES "
                     "friends(conversation_id) ON DELETE CASCADE, changed_at REAL NOT NULL, verified_static BLOB) WITHOUT ROWID")
        base.execute("INSERT OR REPLACE INTO friend_keys SELECT conversation_id, ?, NULL FROM friends", (time.time(),))
    base.commit()
    base.execute("PRAGMA wal_checkpoint").fetchall()
    base.close()


print("installed", subprocess.run([str(old), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode, version(), flush=True)
start()
time.sleep(15)
bo = Peer(helper, work, "bo")
bo.ask("set_name", name="Bo Lindgren")
box = bo.sub("list")
click("addFriends")
click("friendsId")
paste(bo.friends_id())
keyboard.send_keys("{ENTER}")
asking = lambda d: [r for r in d.get("rows", []) + d.get("requests", []) for a in r.get("actions", []) if a.get("action") == "accept_request"]
chat = asking(bo.wait(box, asking, 120))[0]["conversation_id"]
bo.ask("accept_request", conversation_id=chat)
time.sleep(4)
click("closeAdd")
bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="Written before the update")
screen.chat("Bo Lindgren")
find(text="Written before the update", seconds=60)

code = subprocess.run([str(new), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]).returncode
start()
time.sleep(6)
say("updated:", code, version())
screen.chat("Bo Lindgren")
find(text="Written before the update", seconds=30)
view = bo.ask("open_conversation", conversation_id=chat)["subscription"]
click("composer")
paste("Hello from the new version")
keyboard.send_keys("{ENTER}")
bo.wait(view, lambda d: "Hello from the new version" in str(d), 150)
say("Bo has Ada's message")

page()
first = digits(find("comparisonCode").element_info.name)
theirs = bo.sub("details", conversation_id=chat)
shown = lambda d: digits((d.get("verification") or {}).get("comparison_code"))
say("code on Ada's page:", len(first), "digits; the same with Bo:", first == shown(bo.wait(theirs, shown)))
shot("first-code")
click("mark_verified")
time.sleep(2)
say("after The codes match:", [w for w in words() if "erified" in w])
shot("verified")

bo.stop()
another_key_known()
start()
time.sleep(4)
page()
bo = Peer(helper, work, "bo")
changed = time.monotonic()
if not shown_only:
    first = digits(find("comparisonCode").element_info.name)
    say("the code of the key she knows now:", len(first), "digits")
    bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="Sent with the new key")
    # A message alone goes by the host. A call needs the two to connect, and only then does Ada see Bo's key.
    call = bo.ask("call_start", conversation_id=chat)["call_id"]
    until = time.monotonic() + 150
    while time.monotonic() < until and "This may not be Bo" not in screen.tree(400):
        if bo.ask("call_poll")["state"] == "idle":
            time.sleep(3)
            call = bo.ask("call_start", conversation_id=chat)["call_id"]
    if bo.ask("call_poll")["state"] != "idle":
        bo.ask("call_end", call_id=call)
    logs = {"ada": next(pathlib.Path(os.environ["LOCALAPPDATA"]).glob("SZChat/**/friends.sqlite")).parent, "bo": bo.state}
    for who, folder in logs.items():
        for log in folder.glob("helper.log*"):
            shutil.copy(log, pathlib.Path("shots") / f"{who}-{log.name}.txt")
find(text="This may not be Bo", seconds=30)
say("the warning came after", round(time.monotonic() - changed), "s")
time.sleep(2)
for line in words():
    print("   ", line, flush=True)
shot("changed")
second = digits(find("comparisonCode").element_info.name)
theirs = bo.sub("details", conversation_id=chat)
say("new code:", len(second), "digits; another than before:", second != first, "(expected: not)" if shown_only else "",
    "; the same with Bo:", second == shown(bo.wait(theirs, shown)))

pipes = [p for root in ("LOCALAPPDATA", "APPDATA") for p in pathlib.Path(os.environ[root]).glob("SZChat/**/helper.pipe")]
ada = Guest(pipes[0])
hers = ada.sub("list")
person = [r for r in ada.wait(hers, lambda d: d.get("rows"))["rows"] if "Bo Lindgren" in str(r)][0]["conversation_id"]
state = ada.sub("details", conversation_id=person)
now = ada.wait(state, shown)["verification"]["comparison_code"]
wrong = now[:-1] + str((int(now[-1]) + 1) % 10)
for what, fields in (("one digit wrong", {"comparison_code": wrong}), ("the old code", {"comparison_code": " ".join(re.findall(".{5}", first))}),
                     ("no code", {})):
    if shown_only and what == "the old code":
        continue
    for command in ("mark_verified", "accept_key_change")[:1 if not fields else 2]:
        try:
            ada.ask(command, conversation_id=person, **fields)
            say(command, "with", what, "was TAKEN")
        except AssertionError as error:
            say(command, "with", what, "refused:", str(error)[:160])
find(text="This may not be Bo", seconds=5)
say("still warned after the wrong codes")

click("mark_verified")
time.sleep(3)
after = words()
say("after The codes match: warning gone:", not any("may not be" in w for w in after), [w for w in after if "erified" in w],
    "code kept:", digits(find("comparisonCode").element_info.name) == second)
shot("compared")
click("infoBack")
time.sleep(1)
screen.chat("Bo Lindgren")
if shown_only:
    bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="Sent with the new key")
find(text="Sent with the new key", seconds=150)
view = bo.ask("open_conversation", conversation_id=chat)["subscription"]
click("composer")
paste("Now to the new key")
keyboard.send_keys("{ENTER}")
bo.wait(view, lambda d: "Now to the new key" in str(d), 150)
say("messages go both ways with the new key")
shot("chat-after")
bo.stop()
