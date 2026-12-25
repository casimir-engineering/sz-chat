"""A changed key in messages left at the host while nobody of the two is there together.

left.py <published installer> <new installer> <helper> <released helper> <folder>"""

import os
import pathlib
import re
import secrets
import shutil
import sqlite3
import subprocess
import sys
import time

import win32crypt
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey
from pywinauto import keyboard, mouse

import screen
from peer import Peer
from screen import click, find, shot

old, new, helper, released, work = (pathlib.Path(a).resolve() for a in sys.argv[1:6])
home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat"
began = time.monotonic()
WARNING = "This may not be Bo"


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


def code():
    return digits(find("comparisonCode").element_info.name)


def another_key(state):
    """The same identity with another connection key, which the identity vouches for."""
    file = state / "keys" / "identity.dpapi"
    bound = b"Shenzhen Friends key store 1\0identity"
    about, item = win32crypt.CryptUnprotectData(file.read_bytes(), bound, None, None, 1)
    assert len(item) == 133 and item[:5] == b"SZFI\x01"
    raw = bytearray(secrets.token_bytes(32))
    raw[0] &= 248
    raw[31] = raw[31] & 127 | 64
    public = X25519PrivateKey.from_private_bytes(bytes(raw)).public_key().public_bytes_raw()
    item = item[:37] + bytes(raw) + item[69:101] + public
    file.write_bytes(win32crypt.CryptProtectData(item, about, bound, None, None, 1))


def tell(peer, text):
    peer.ask("send_message", conversation_id=chats[peer.name], client_token=secrets.token_hex(16), text=text)


def quit_ada():
    subprocess.run([str(home / "SZ Chat.exe"), "--quit"], timeout=20)
    time.sleep(3)


def leave(peer, text):
    """Ada is away: the message stays at the host. Then its writer goes too."""
    view = peer.ask("open_conversation", conversation_id=chats[peer.name])["subscription"]
    tell(peer, text)
    until, state = time.monotonic() + 30, ""
    while time.monotonic() < until:
        try:
            peer.next(time.monotonic() + 1)
        except TimeoutError:
            pass
        own = [i for i in peer.views.get(view, {}).get("items", []) if text in str(i)]
        state = str(own[-1].get("status") or own[-1].get("delivery") or "")[:200] if own else ""
    say(peer.name, "left:", repr(text), "; its state there:", state)
    peer.stop()
    peer.process.wait()


def befriend(peer, name):
    peer.ask("set_name", name=name)
    box = peer.sub("list")
    click("addFriends")
    click("friendsId")
    paste(peer.friends_id())
    keyboard.send_keys("{ENTER}")
    asking = lambda d: [r for r in d.get("rows", []) + d.get("requests", []) for a in r.get("actions", []) if a.get("action") == "accept_request"]
    chats[peer.name] = asking(peer.wait(box, asking, 120))[0]["conversation_id"]
    peer.ask("accept_request", conversation_id=chats[peer.name])
    time.sleep(4)
    click("closeAdd")


def meets(peer, name):
    """The two connect for sure: a call that nobody answers."""
    screen.chat(name)
    call = peer.ask("call_start", conversation_id=chats[peer.name])["call_id"]
    find(text="Online", seconds=150)
    time.sleep(3)
    if peer.ask("call_poll")["state"] != "idle":
        peer.ask("call_end", call_id=call)
    time.sleep(6)


def warned():
    return any(WARNING in w for w in words())


def codes():
    return [digits(w) for w in words() if len(digits(w)) == 40]


def seen(text):
    return text in screen.tree(600)


chats = {}
print("installed", subprocess.run([str(old), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode, version(), flush=True)
start()
time.sleep(15)
bo, cy = Peer(helper, work, "bo"), Peer(released, work, "cy")
befriend(bo, "Bo Lindgren")
befriend(cy, "Cy Moreau")
done = subprocess.run([str(new), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]).returncode
start()
time.sleep(6)
say("updated:", done, version())
meets(bo, "Bo Lindgren")
meets(cy, "Cy Moreau")
screen.chat("Bo Lindgren")
page()
click("mark_verified")
time.sleep(2)
first = code()
say("compared:", len(first), "digits", [w for w in dict.fromkeys(words()) if "erified" in w])

quit_ada()
leave(cy, "Left by Cy with the released version")
leave(bo, "Left by Bo with the known key")
start()
time.sleep(5)
screen.chat("Cy Moreau")
find(text="Left by Cy with the released version", seconds=90)
say("Cy's message is there; a warning anywhere:", seen("This may not be") or seen("Check that it"))
screen.chat("Bo Lindgren")
find(text="Left by Bo with the known key", seconds=90)
say("Bo's message is there; a warning anywhere:", seen("This may not be") or seen("Check that it"))
shot("no-warning")

# Somebody who has Bo's identity but not the key Ada compared, with a version that doesn't sign.
quit_ada()
other = work / "other"
shutil.copytree(work / "bo", other)
another_key(other / "SZChat" / "Friends")
impostor = Peer(released, work, "other")
chats["other"] = chats["bo"]
leave(impostor, "Left by somebody else")
file = next(pathlib.Path(os.environ["LOCALAPPDATA"]).glob("SZChat/**/friends.sqlite"))
base = sqlite3.connect(file)  # Bo's app has been signing for two hours, not for two minutes.
print("signing for longer:", base.execute("UPDATE mailbox_keys SET signs_since = signs_since - 7200").rowcount, flush=True)
base.commit()
base.execute("PRAGMA wal_checkpoint").fetchall()
base.close()
start()
until = time.monotonic() + 120
while "Check that it" not in screen.tree(400) and time.monotonic() < until:
    time.sleep(1)
say("warned with nobody online:", seen("Check that it"), "; the message is shown:", seen("Left by somebody else"))
page()
shot("left-warning")
buttons = lambda: [b.element_info.name for b in screen.parts(control_type="Button") if b.element_info.name.startswith(("Continue", "The codes", "Cancel", "Block"))]
say("page: warned:", warned(), "; codes:", codes(), "; buttons:", buttons())
click("accept_key_change")
time.sleep(1.5)
shot("left-question")
say("the question:", buttons(), [t for t in ("Continue anyway?", "If somebody else is pretending") if seen(t)])
next(b for b in screen.parts(control_type="Button") if b.element_info.name == "Continue").click_input()
time.sleep(4)
shot("left-continued")
say("after Continue anyway: warned:", warned(), "; codes offered:", codes(), "; buttons:", buttons())
click("infoBack")
screen.chat("Bo Lindgren")
find(text="Left by somebody else", seconds=60)
say("the message is shown now")
page()
say("still no code:", codes() == [])
bo = Peer(helper, work, "bo")
tell(bo, "Bo is really here")
since = time.monotonic()
while not codes() and time.monotonic() - since < 120:
    if time.monotonic() - since > 30 and bo.ask("call_poll")["state"] == "idle":
        bo.ask("call_start", conversation_id=chats["bo"])
    time.sleep(1)
say("the code came by itself", round(time.monotonic() - since), "s after Bo was back; the one compared before:", codes() == [first], "; warned:", warned())
if bo.ask("call_poll")["state"] != "idle":
    bo.ask("call_end", call_id=bo.ask("call_poll")["call_id"])
time.sleep(3)
shot("code-is-back")
click("mark_verified")
time.sleep(3)
say("after The codes match:", [w for w in dict.fromkeys(words()) if "erified" in w])
click("infoBack")
screen.chat("Bo Lindgren")
find(text="Bo is really here", seconds=90)
say("line in the chat:", seen("Messages above may be from somebody else"))
shot("chat")

# The same with a signed message: Bo has another key, writes while Ada is away, and goes.
quit_ada()
bo.stop()
bo.process.wait()
another_key(bo.state)
bo = Peer(helper, work, "bo")
leave(bo, "Left with another key")
start()
until = time.monotonic() + 120
while "Check that it" not in screen.tree(400) and time.monotonic() < until:
    time.sleep(1)
say("Bo's new key, nobody online: warned:", seen("Check that it"), "; the message is shown:", seen("Left with another key"))
page()
shot("new-key-left")
say("page: warned:", warned(), "; digits:", [len(c) for c in codes()], "; another code than before:", codes() != [first], "; buttons:", buttons())
