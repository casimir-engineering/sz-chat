"""A friend's key changes: the warning, the new code, a wrong one, and the right one. Starts from the published version.

key.py <published installer> <new installer> <helper> <folder> [notice]

Both profiles are put into the state they have once another key was noticed: what follows is tried. With "notice", Ada only
knows another key for Bo, and the two can meet over the internet alone: the warning has to come by itself."""

import os
import pathlib
import re
import secrets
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
notice = sys.argv[5:] == ["notice"]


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


def another_key_known(file):
    """The profile gets the state it has once a friend showed another key: that one waits, the known one is another."""
    base = sqlite3.connect(file)
    if notice:
        print("friends changed:", base.execute("UPDATE friends SET static_pk = randomblob(32)").rowcount, flush=True)
        base.commit()
        base.execute("PRAGMA wal_checkpoint").fetchall()
        return base.close()
    count = base.execute("UPDATE friends SET pending_static_pk = static_pk, key_change_pending = 1, "
                         "static_pk = randomblob(32), verified = 0, verified_at = NULL, auto_accept = 0").rowcount
    base.execute("CREATE TABLE IF NOT EXISTS friend_keys(conversation_id TEXT PRIMARY KEY NOT NULL REFERENCES "
                 "friends(conversation_id) ON DELETE CASCADE, changed_at REAL NOT NULL, verified_static BLOB) WITHOUT ROWID")
    base.execute("INSERT OR REPLACE INTO friend_keys SELECT conversation_id, ?, NULL FROM friends", (time.time(),))
    base.commit()
    base.execute("PRAGMA wal_checkpoint").fetchall()
    base.close()
    print("friends changed:", count, flush=True)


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
for name in ("SZ Chat.exe", "szchat-helper.exe"):
    subprocess.run(["taskkill", "/F", "/IM", name], capture_output=True)
time.sleep(2)
another_key_known(next(pathlib.Path(os.environ["LOCALAPPDATA"]).glob("SZChat/**/friends.sqlite")))
if not notice:
    another_key_known(bo.state / "friends.sqlite")
start()
time.sleep(4)
page()
if notice:
    other = digits(find("comparisonCode").element_info.name)
    say("before Bo connects:", [w for w in words() if "erified" in w or "may not be" in w])
bo = Peer(helper, work, "bo")
if notice:
    bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="Hello from Bo")
    called = time.monotonic()
    until, alone = called + 60, True
    while time.monotonic() < until and "This may not be Bo" not in screen.tree(400):
        try:
            bo.next(time.monotonic() + 1)
        except TimeoutError:
            pass
    if "This may not be Bo" not in screen.tree(400):
        # A message goes by the host. For a call the two have to connect.
        alone, called = False, time.monotonic()
        bo.ask("call_start", conversation_id=chat)
    find(text="This may not be Bo", seconds=90)
    say("the warning came by itself after", round(time.monotonic() - called), "s", "with a message" if alone else "with a call")
    state = bo.ask("call_poll")
    if state["state"] != "idle":
        bo.ask("call_end", call_id=state["call_id"])
    say("another code than before:", digits(find("comparisonCode").element_info.name) != other)
find(text="This may not be Bo", seconds=30)
time.sleep(2)
for line in words():
    print("   ", line, flush=True)
shot("changed")
second = digits(find("comparisonCode").element_info.name)
theirs = bo.sub("details", conversation_id=chat)
bobs = bo.wait(theirs, shown)
say("code in the warning:", len(second), "digits; the same with Bo:", second == shown(bobs), "; Bo is warned too:", bool(bobs.get("key_change")))

if not notice:
    right = bobs["verification"]["comparison_code"]
    wrong = right[:-1] + str((int(right[-1]) + 1) % 10)
    for command, what, fields in (("mark_verified", "one digit wrong", {"comparison_code": wrong}), ("mark_verified", "no code", {}),
                                  ("accept_key_change", "one digit wrong", {"comparison_code": wrong})):
        try:
            bo.ask(command, conversation_id=chat, **fields)
            say(command, "with", what, "was TAKEN")
        except AssertionError as error:
            say(command, "with", what, "refused:", str(error)[:160])
    bo.ask("mark_verified", conversation_id=chat, comparison_code=right)
    after = bo.wait(theirs, lambda d: (d.get("verification") or {}).get("state") == "verified", 20)
    say("the right code was taken; Bo's warning gone:", not after.get("key_change"))

click("mark_verified")
time.sleep(3)
after = words()
say("after The codes match: warning gone:", not any("may not be" in w for w in after), [w for w in after if "erified" in w],
    "code kept:", digits(find("comparisonCode").element_info.name) == second)
shot("compared")
click("infoBack")
time.sleep(1)
screen.chat("Bo Lindgren")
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
