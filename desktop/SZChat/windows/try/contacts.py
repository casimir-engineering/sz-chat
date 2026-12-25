"""What came with 51: the text stays in place while messages arrive, the contacts, and Translate for one message.

contacts.py <published installer> <new installer> <helper> <folder>"""

import os
import pathlib
import secrets
import subprocess
import sys
import time
import traceback

from PIL import Image
from pywinauto import keyboard

import screen
from peer import Peer
from screen import click, find, parts, shot, typed

old, new, helper, work = (pathlib.Path(a).resolve() for a in sys.argv[1:5])
work.mkdir(parents=True, exist_ok=True)
home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat"
began, failed = time.monotonic(), []


def say(*words):
    print(f"RESULT [{time.monotonic() - began:5.1f}]", *words, flush=True)


def paste(text):
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value $env:CLIP"], env=dict(os.environ, CLIP=text), check=True)
    keyboard.send_keys("^v")
    time.sleep(0.5)


def start():
    subprocess.Popen([str(home / "SZ Chat.exe")], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    screen.window(60)
    time.sleep(5)


def leave():
    subprocess.run([str(home / "SZ Chat.exe"), "--quit"], timeout=30)
    time.sleep(4)


def there(name):
    return [w for w in parts() if (w.element_info.automation_id or "").split(".")[-1] == name and w.is_visible()]


def value(name):
    item = find(name)
    return item.iface_value.CurrentValue


def step(what):
    def run(work):
        try:
            work()
        except Exception:
            failed.append(what)
            print("FAILED", what, flush=True)
            traceback.print_exc()
            shot("failed")
            keyboard.send_keys("{ESC}")
            time.sleep(1)
            keyboard.send_keys("{ESC}")
    return run


print("installed", subprocess.run([str(old), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode, flush=True)
start()
time.sleep(10)
asking = lambda d: [r for r in d.get("rows", []) + d.get("requests", []) for a in r.get("actions", []) if a.get("action") == "accept_request"]
click("addFriends")
NAMES = ("张伟", "Élodie Roux", "曾国藩", "阿姨", "Bo Lindgren")
peers = []
for i, name in enumerate(NAMES):
    peer = Peer(helper, work, f"p{i}")
    peer.ask("set_name", name=name)
    box = peer.sub("list")
    click("friendsId")
    keyboard.send_keys("^a")
    paste(peer.friends_id())
    keyboard.send_keys("{ENTER}")
    chat = asking(peer.wait(box, asking, 120))[0]["conversation_id"]
    peer.ask("accept_request", conversation_id=chat)
    time.sleep(4)
    peers.append(peer)
bo = peers[-1]
click("closeAdd")
write = lambda text: bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text=text)
write("Read before the update")
screen.chat("Bo Lindgren")
find(text="Read before the update", seconds=60)
time.sleep(3)
leave()
for i in range(20):
    write(f"Line {i + 1} of what you missed")
print("updated", subprocess.run([str(new), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]).returncode, flush=True)
start()


@step("text stays in place")
def _():
    find(text="Line 20 of what you missed", seconds=60)
    screen.chat("Bo Lindgren")
    shot("just-opened")
    for i in range(20):
        write(f"Line {i + 21} of what you missed")
    time.sleep(8)
    shot("opened")
    top = lambda text: next((w.element_info.rectangle.top for w in parts() if w.element_info.name == text), None)
    before = top("New messages")
    say("line New messages at", before, "; button:", find("latest").element_info.name)
    for i in range(5):
        write(f"Line {i + 41} of what you missed")
        time.sleep(1)
    time.sleep(6)
    say("after five more at", top("New messages"), "; button:", find("latest").element_info.name)
    shot("five-more")
    click("latest")
    time.sleep(1.5)
    write("Arrives while at the end")
    find(text="Arrives while at the end", seconds=30)
    time.sleep(1)
    say("at the end it follows; button gone:", not there("latest"))


@step("translate one message")
def _():
    write("Das Wetter ist heute sehr schön und wir gehen an den Hafen.")
    find(text="Das Wetter", seconds=30)
    time.sleep(2)
    shot("german")
    if not there("composer"):
        screen.chat("Bo Lindgren")
    edge = screen.window().element_info.rectangle.left
    line = [w for w in parts(control_type="Text") if (w.element_info.name or "").startswith("Das Wetter") and w.element_info.rectangle.left > edge + 350][-1]
    line.click_input(button="right")
    time.sleep(1)
    shot("menu")
    say("Translate in the menu:", [w.element_info.name for w in parts(control_type="MenuItem")])
    click(text="Translate", kind="MenuItem")
    time.sleep(2)
    shot("translate")
    say("windows after Translate:", [w.window_text() for w in screen.windows()] + [w.element_info.name for w in parts(control_type="Window")])
    keyboard.send_keys("{ESC}")
    time.sleep(1)


@step("contacts")
def _():
    file = work / "plan.pdf"
    file.write_bytes(b"%PDF-1.4\n" + secrets.token_bytes(50_000))
    bo.ask("send_files", conversation_id=chat, client_token=secrets.token_hex(16), files=[{"path": str(file), "display_name": file.name}])
    find(text="Accept", kind="Button", seconds=60)
    click("contacts")
    time.sleep(2)
    shot("contacts")
    rows = lambda: [w.element_info.name for w in parts(control_type="ListItem") if w.is_visible()]
    say("in order:", rows())
    paste("张")
    time.sleep(1)
    say("search 张:", rows())
    shot("search")
    keyboard.send_keys("{ENTER}")
    time.sleep(2)
    say("Enter opens the person:", bool(there("friendInfo")))
    shot("person")


for peer in peers:
    peer.stop()
say("FAILED: " + ", ".join(failed) if failed else "all steps done")
