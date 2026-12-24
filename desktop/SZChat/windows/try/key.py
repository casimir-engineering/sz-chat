"""A friend's key changes: the warning, the new code, a wrong one, and the right one. Starts from the published version.

key.py <published installer> <new installer> <helper> <folder>"""

import os
import pathlib
import queue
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


def certified_new_key(state):
    """The same identity with another connection key, as after a reinstalled or a copied device."""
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
time.sleep(1)
certified_new_key(bo.state)
bo = Peer(helper, work, "bo")
changed = time.monotonic()
bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="Sent with the new key")
find(text="This may not be Bo", seconds=180)
say("the warning came after", round(time.monotonic() - changed), "s")
time.sleep(2)
for line in words():
    print("   ", line, flush=True)
shot("changed")
second = digits(find("comparisonCode").element_info.name)
theirs = bo.sub("details", conversation_id=chat)
say("new code:", len(second), "digits; another than before:", second != first,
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
find(text="Sent with the new key", seconds=150)
view = bo.ask("open_conversation", conversation_id=chat)["subscription"]
click("composer")
paste("Now to the new key")
keyboard.send_keys("{ENTER}")
bo.wait(view, lambda d: "Now to the new key" in str(d), 150)
say("messages go both ways with the new key")
shot("chat-after")
bo.stop()
