"""What came with 50: the first new message, several photos, a picture while naming, the assistant's memory and its key.

place.py <published installer> <new installer> <helper> <folder>"""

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


def friend(name):
    peer = Peer(helper, work, name.lower())
    peer.ask("set_name", name=name + " Lindgren")
    box = peer.sub("list")
    click("friendsId")
    keyboard.send_keys("^a")
    paste(peer.friends_id())
    keyboard.send_keys("{ENTER}")
    place = asking(peer.wait(box, asking, 120))[0]["conversation_id"]
    peer.ask("accept_request", conversation_id=place)
    time.sleep(4)
    return peer, place


cy, _ = friend("Cy")
bo, chat = friend("Bo")
click("closeAdd")
write = lambda text: bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text=text)
write("Read before the update")
screen.chat("Bo Lindgren")
find(text="Read before the update", seconds=60)
time.sleep(3)
leave()
for i in range(40):
    write(f"Line {i + 1} of what you missed")
print("updated", subprocess.run([str(new), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]).returncode, flush=True)
start()
time.sleep(20)


@step("first new message")
def _():
    screen.chat("Bo Lindgren")
    time.sleep(2)
    shot("first-new")
    line = find("newMessages", seconds=10).element_info.rectangle
    say("line New messages at", line.top, "; button:", find("latest").element_info.name)
    top = lambda: next(w.element_info.rectangle.top for w in parts() if w.element_info.name == "New messages")
    before = top()
    for i in range(5):
        write(f"Line {i + 41} of what you missed")
    time.sleep(8)
    say("after five more: button:", find("latest").element_info.name, "; the messages moved by", top() - before)
    shot("five-more")
    click("latest")
    time.sleep(1.5)
    shot("newest")
    say("newest shown:", bool(find(text="Line 45 of what you missed")), "; button gone:", not there("latest"))


@step("photos")
def _():
    files = []
    for name, color in (("red", (200, 40, 40)), ("green", (40, 160, 60)), ("blue", (40, 70, 200))):
        file = work / f"{name}.jpg"
        Image.new("RGB", (900, 600), color).save(file, quality=90)
        files.append({"path": str(file), "display_name": file.name})
    bo.ask("send_files", conversation_id=chat, client_token=secrets.token_hex(16), files=files)
    find(text="Accept", kind="Button", seconds=60)
    until = time.monotonic() + 60
    while time.monotonic() < until and len(there("messagePicture")) < 3:
        ready = [w for w in parts(control_type="Button") if w.element_info.name == "Accept" and w.is_visible()]
        if ready:
            ready[0].click_input()
        time.sleep(2)
    shot("photos")
    there("messagePicture")[-1].click_input()
    time.sleep(2)
    titles = lambda: [w.window_text() for w in screen.windows()] + [w.element_info.name for w in parts(control_type="Window")]
    say("preview:", titles())
    shot("photo")
    keyboard.send_keys("{LEFT}")
    time.sleep(1)
    say("after the left arrow:", titles())
    shot("photo-before")
    keyboard.send_keys("{ESC}")
    time.sleep(1)


@step("languages")
def _():
    click("menu")
    time.sleep(2)
    say("Languages in the profile:", bool(there("languages")), "; Translation:", bool([w for w in parts() if w.element_info.name == "Translation"]))
    shot("profile")
    click("infoBack") if there("infoBack") else keyboard.send_keys("{ESC}")


@step("picture while naming a group")
def _():
    click("newGroup")
    click("groupName")
    typed("Harbour")
    for name in ("Bo Lindgren", "Cy Lindgren"):
        click(text=name, kind="ListItem")
        keyboard.send_keys("{SPACE}")
    click("newGroupPicture")
    time.sleep(1)
    icons = [w for w in parts(control_type="RadioButton") if "icon-" in w.element_info.automation_id]
    if icons:
        icons[7].click_input()
    time.sleep(1)
    shot("group-picture")
    click("usePicture")
    time.sleep(1)
    shot("group-named")
    click("create_group")
    time.sleep(3)
    shot("group-made")


@step("assistant")
def _():
    click("assistant")
    time.sleep(2)
    shot("assistant")
    if not there("assistantAgentName"):
        click("assistantSettings")
    find("assistantAgentName")
    shot("assistant-settings")
    click("assistantEnterKey")
    time.sleep(1)
    find("pictureKey")
    paste("not-a-key-only-for-this-try")
    shot("key")
    click("saveKey")
    time.sleep(1)
    say("key after saving:", find("assistantKeyState").element_info.name)
    if not value("assistantModel"):
        click("assistantModel")
        paste("openai/gpt-4.1-mini")
    click("assistantSettingsSave")
    time.sleep(3)
    shot("assistant-ready")
    field = [w for w in parts() if w.element_info.name == "Message the assistant" and w.is_visible()][0]
    field.click_input()
    paste("Harbour words to find again")
    time.sleep(2)
    shot("assistant-draft")
    leave()
    kept = [f for f in pathlib.Path(os.environ["LOCALAPPDATA"]).glob("SZChat/Assistant/**/*") if f.is_file()]
    say("files:", [(f.stat().st_size, b"Harbour" in f.read_bytes()) for f in kept], "(size, readable)")
    start()
    click("assistant")
    time.sleep(3)
    shot("assistant-again")
    field = [w for w in parts() if w.element_info.name == "Message the assistant" and w.is_visible()][0]
    say("still in the field:", field.iface_value.CurrentValue)
    click("assistantSettings")
    say("key after the restart:", find("assistantKeyState").element_info.name)
    shot("key-again")
    click("assistantForgetKey")
    time.sleep(1)
    shot("forget")
    asked = [w for w in parts(control_type="Button") if w.element_info.name == "Forget key" and w.is_visible()]
    max(asked, key=lambda w: w.element_info.rectangle.top).click_input()
    time.sleep(1)
    say("key after forgetting:", find("assistantKeyState").element_info.name)
    left = subprocess.run(["cmdkey", "/list"], capture_output=True, text=True).stdout
    say("in Windows' store:", "SZ Chat: OpenRouter" in left)


bo.stop()
cy.stop()
say("FAILED: " + ", ".join(failed) if failed else "all steps done")
