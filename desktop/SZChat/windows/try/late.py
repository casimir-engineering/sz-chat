"""A message of the friend's earlier key arrives after the new one was compared: that is no reason to warn.

late.py <published 48> <new installer> <helper> <folder>"""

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

import win32gui

import screen
from peer import Peer
from screen import click, find, shot

old, new, helper, work = (pathlib.Path(a).resolve() for a in sys.argv[1:5])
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


def goes_off(name):
    """What was written long ago leaves now; nothing new is written."""
    peer = Peer(late, work, name)
    view = peer.ask("open_conversation", conversation_id=chats[name])["subscription"]
    until, state = time.monotonic() + 40, ""
    while time.monotonic() < until and "relay" not in state:
        try:
            peer.next(time.monotonic() + 1)
        except TimeoutError:
            pass
        own = [i for i in peer.views.get(view, {}).get("items", []) if "with the old key" in str(i)]
        state = str(own[-1].get("status")) if own else ""
    say(name, "sends what waited; its state there:", state)
    time.sleep(3)
    peer.stop()
    peer.process.wait()


def network(on):
    """Whether the helper that writes the late messages reaches anything."""
    command = "Remove-NetFirewallRule -DisplayName late" if on else f"New-NetFirewallRule -DisplayName late -Direction Outbound -Program '{late}' -Action Block | Out-Null"
    print("network for the late helper:", on, subprocess.run(["powershell", "-NoProfile", "-Command", command], capture_output=True, text=True).stderr[:200], flush=True)


def until_warned(seconds):
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        if "Check that it" in screen.tree(400):
            return True
        time.sleep(1)
    return False


def verified():
    return [w for w in dict.fromkeys(words()) if "erified" in w]


def theirs(peer):
    view = peer.sub("details", conversation_id=chats["bo"])
    return digits(peer.wait(view, lambda d: (d.get("verification") or {}).get("comparison_code"))["verification"]["comparison_code"])


def meets_again():
    call = bo.ask("call_start", conversation_id=chats["bo"])["call_id"]
    until = time.monotonic() + 150
    while "Online" not in screen.tree(400) and time.monotonic() < until and not warned_anywhere():
        time.sleep(1)
    time.sleep(3)
    if bo.ask("call_poll")["state"] != "idle":
        bo.ask("call_end", call_id=call)
    time.sleep(5)


def warned_anywhere():
    return seen("Check that it") or seen(WARNING)


chats = {}
late = work / "late" / "szchat-helper.exe"
late.parent.mkdir(parents=True, exist_ok=True)
shutil.copy(helper, late)
print("installed", subprocess.run([str(old), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode, version(), flush=True)
start()
time.sleep(15)
bo = Peer(helper, work, "bo")
befriend(bo, "Bo Lindgren")
meets(bo, "Bo Lindgren")
page()
first = code()
click("mark_verified")
time.sleep(2)
say("first key compared:", first == theirs(bo), verified())
bo.stop()
bo.process.wait()

# Two messages written with the first key that cannot leave yet.
network(False)
for name in ("late1", "late2"):
    shutil.copytree(work / "bo", work / name)
    chats[name] = chats["bo"]
    leave(Peer(late, work, name), "Written with the old key, " + name)
network(True)

another_key(bo.state)
bo = Peer(helper, work, "bo")
tell(bo, "From the new key")
say("warned about the new key:", until_warned(90))
second = code()
say("its code is the same with Bo:", second == theirs(bo), "; another than before:", second != first)
click("accept_key_change")
time.sleep(1.5)
next(b for b in screen.parts(control_type="Button") if b.element_info.name == "Continue").click_input()
time.sleep(4)
click("mark_verified")
time.sleep(3)
say("continued, then compared:", verified())
click("infoBack")
screen.chat("Bo Lindgren")
meets_again()
bo.stop()
bo.process.wait()

quit_ada()
goes_off("late1")
start()
say("48, a message of the old key arrives: warned:", until_warned(90))
page()
shot("false-warning")
say("48: page: warned:", warned(), verified(), "; the code is the new key's:", codes() == [second], "; the old key's:", codes() == [first])

done = subprocess.run([str(new), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]).returncode
start()
time.sleep(8)
say("updated:", done, version(), "; warned:", until_warned(40))
page()
shot("after-the-update")
say("49: page: warned:", warned(), verified(), "; the code is the new key's:", codes() == [second])
bo = Peer(helper, work, "bo")
say("the same with Bo:", codes() == [theirs(bo)])
click("mark_verified")
time.sleep(3)
say("compared again:", verified())
click("infoBack")
screen.chat("Bo Lindgren")
meets_again()
bo.stop()
bo.process.wait()

quit_ada()
goes_off("late2")
start()
say("49, a message of the old key arrives: warned:", until_warned(120))
page()
shot("no-false-warning")
say("49: page: warned:", warned(), verified(), "; the code is the new key's:", codes() == [second])
click("infoBack")
screen.chat("Bo Lindgren")
time.sleep(1)
shot("wide")
window = screen.window().element_info.handle
for wide in (760, 100):
    left, top, right, bottom = win32gui.GetWindowRect(window)
    win32gui.MoveWindow(window, left, top, wide, bottom - top, True)
    time.sleep(1.5)
    real = win32gui.GetWindowRect(window)
    lines = [w for w in screen.parts() if "Messages above may be" in (w.element_info.name or "")]
    say("window", real[2] - real[0], "wide; the line:", [str(w.element_info.rectangle) for w in lines], "in", real)
    shot(f"narrow-{wide}")
bo = Peer(helper, work, "bo")
tell(bo, "Still with the new key")
time.sleep(1)
find(text="Still with the new key", seconds=150)
say("Bo's next message is there; a warning anywhere:", warned_anywhere())
bo.stop()
