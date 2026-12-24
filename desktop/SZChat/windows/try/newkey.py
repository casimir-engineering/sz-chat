"""Bo really gets another key while Ada's window stays open. The two only meet over the internet.

newkey.py <published installer> <new installer> <helper> <folder>"""

import os
import pathlib
import re
import secrets
import subprocess
import sys
import time

import win32crypt
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey
from pywinauto import keyboard, mouse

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


def tell(text):
    bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text=text)


def changes(name):
    """Bo comes back with another key and writes, then calls if that alone doesn't connect the two."""
    global bo
    bo.stop()
    another_key(bo.state)
    bo = Peer(helper, work, "bo")
    since, how = time.monotonic(), "a message"
    tell(f"Bo again, {name} new key")
    while WARNING not in screen.tree(400):
        gone = time.monotonic() - since
        assert gone < 180, "no warning"
        if gone > 45:
            how = "a message and a call"
            if bo.ask("call_poll")["state"] == "idle":
                bo.ask("call_start", conversation_id=chat)
        time.sleep(1)
    say(name + ": the warning came by itself", round(time.monotonic() - since), "s after Bo was back, with", how)
    state = bo.ask("call_poll")
    if state["state"] == "idle":
        state = bo.ask("call_start", conversation_id=chat)
    for _ in range(12):
        time.sleep(1)
        state = bo.ask("call_poll")
    seen = screen.tree(400) + str([w.window_text() for w in screen.windows()]) + str(screen.notices())
    say(name + ": Bo's call while warned, on Bo's side:", state["state"], "; Ada sees a call:", "Answer" in seen or "Decline" in seen,
        "; Ada sees Bo's message:", f"{name} new key" in seen)
    if state["state"] != "idle":
        bo.ask("call_end", call_id=state["call_id"])
    time.sleep(3)
    shot("warned-" + name)
    theirs = bo.sub("details", conversation_id=chat)
    his = digits(bo.wait(theirs, lambda d: (d.get("verification") or {}).get("comparison_code"))["verification"]["comparison_code"])
    say(name + ":", len(his), "digits, the same with Bo:", code() == his, [w for w in dict.fromkeys(words()) if "erified" in w])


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
tell("Written before the update")
screen.chat("Bo Lindgren")
find(text="Written before the update", seconds=60)
done = subprocess.run([str(new), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]).returncode
start()
time.sleep(6)
say("updated:", done, version())
page()
first = code()
click("mark_verified")
time.sleep(2)
say("compared:", len(first), "digits", [w for w in dict.fromkeys(words()) if "erified" in w])

changes("first")
say("another code than before:", code() != first)
second = code()
click("accept_key_change")
time.sleep(1.5)
shot("question")
buttons = lambda: [b.element_info.name for b in screen.parts(control_type="Button") if b.element_info.name in ("Cancel", "Continue")]
say("the question:", buttons(), [t for t in ("Continue without comparing?", "If somebody else is pretending") if t in screen.tree(400)])
click(text="Cancel", kind="Button")
time.sleep(1.5)
say("after Cancel: questions", buttons(), "; still warned:", any(WARNING in w for w in words()))
click("accept_key_change")
time.sleep(1.5)
next(b for b in screen.parts(control_type="Button") if b.element_info.name == "Continue").click_input()
time.sleep(3)
shot("continued")
say("after Continue: questions", buttons(), "; still warned:", any(WARNING in w for w in words()),
    [w for w in dict.fromkeys(words()) if "erified" in w], "; code kept:", code() == second)

click("infoBack")
time.sleep(1)
screen.chat("Bo Lindgren")
find(text="first new key", seconds=90)
say("Bo's message is there after the answer")
page()

changes("second")
click("mark_verified")
time.sleep(3)
say("after The codes match: still warned:", any(WARNING in w for w in words()), [w for w in dict.fromkeys(words()) if "erified" in w])
shot("compared")
click("infoBack")
time.sleep(1)
screen.chat("Bo Lindgren")
tell("From the new key")
find(text="From the new key", seconds=150)
view = bo.ask("open_conversation", conversation_id=chat)["subscription"]
click("composer")
paste("To the new key")
keyboard.send_keys("{ENTER}")
bo.wait(view, lambda d: "To the new key" in str(d), 150)
say("messages go both ways with the new key")
shot("chat")
bo.stop()
bo.process.wait()
say("Bo's helper ended with", bo.process.returncode)
