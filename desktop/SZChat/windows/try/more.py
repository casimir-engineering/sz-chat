"""Group, reaction, edit, delete, reply from a notification, start with Windows, a code in a picture, a small screen."""

import json
import os
import pathlib
import secrets
import subprocess
import sys
import time
import winreg

import qrcode
from pywinauto import Desktop, keyboard, mouse

import screen
from peer import Peer
from screen import click, find, shot

work = pathlib.Path(sys.argv[2]).resolve()
app = os.path.join(os.environ["LOCALAPPDATA"], "Programs", "SZ Chat", "SZ Chat.exe")
bo = Peer(pathlib.Path(sys.argv[1]).resolve(), work, "bo")
failed = []


def step(name):
    def run(check):
        try:
            print(name + ":", check(), flush=True)
        except Exception as error:
            failed.append(name)
            print(name, "FAILED", type(error).__name__, str(error)[:300], flush=True)
            shot("failed-" + name.split()[0])
            keyboard.send_keys("{ESC}")
    return run


def token():
    return secrets.token_hex(16)


def data(text):
    return lambda d: text in json.dumps(d, ensure_ascii=False)


box = bo.sub("list")
chat = [r for r in bo.wait(box, lambda d: d.get("rows"))["rows"] if r.get("conversation_id") and r["conversation_id"] != "you"][0]["conversation_id"]
view = bo.ask("open_conversation", conversation_id=chat)["subscription"]
screen.chat("Bo Lindgren")
time.sleep(5)


@step("message menu")
def _():
    click("composer")
    screen.typed("Lunch at noon")
    keyboard.send_keys("{ENTER}")
    bo.wait(view, data("Lunch at noon"), 60)
    item = [i for i in bo.views[view]["items"] if "Lunch at noon" in json.dumps(i)][0]
    bo.ask("react", conversation_id=chat, item_id=item.get("item_id") or item["id"], emoji="👍")
    find(text="👍", seconds=30)
    click(text="Lunch at noon", button="right")
    shot("menu")
    keyboard.send_keys("{ESC}")
    return "see the picture"


@step("edit and delete")
def _():
    click(text="Lunch at noon", button="right")
    keyboard.send_keys("{UP}{ENTER}")
    time.sleep(1)
    keyboard.send_keys("^a")
    screen.typed("Lunch at one")
    keyboard.send_keys("{ENTER}")
    bo.wait(view, data("Lunch at one"), 60)
    time.sleep(1)
    shot("edited")
    click(text="Lunch at one", button="right")
    keyboard.send_keys("{UP}{UP}{ENTER}")
    time.sleep(1)
    shot("delete")
    [w for w in screen.window().descendants(control_type="Button") if w.element_info.name.startswith("Delete")][-1].click_input()
    bo.wait(view, lambda d: not data("Lunch at one")(d), 60)
    return "Bo saw both"


@step("group")
def _():
    cy = Peer(pathlib.Path(sys.argv[1]).resolve(), work, "cy")
    cy.ask("set_name", name="Cy")
    friends = cy.sub("list")
    cy.ask("add_by_id", friends_id=bo.friends_id())
    asking = lambda d: [r for r in d.get("rows", []) + d.get("requests", []) for a in r.get("actions", []) if a.get("action") == "accept_request"]
    bo.ask("accept_request", conversation_id=asking(bo.wait(box, asking, 90))[0]["conversation_id"])
    third = lambda d: [r["conversation_id"] for r in d.get("rows", []) if '"Cy"' in json.dumps(r) and not r.get("actions")]
    time.sleep(6)
    both = [chat, third(bo.wait(box, third, 60))[0]]
    group = bo.ask("create_group", distribution="owner", title="周末 Weekend", conversation_ids=both, client_token=token())["group_id"]
    seen = bo.sub("group_conversation", group_id=group)
    bo.wait(seen, lambda d: d)
    try:
        screen.chat("周末 Weekend")
    except TimeoutError:
        print("Bo's group:", json.dumps(bo.views[seen], ensure_ascii=False)[:1500])
        print(screen.tree(90))
        raise
    time.sleep(2)
    shot("invited")
    time.sleep(1)
    names = [w for w in screen.window().descendants(control_type="Button") if w.element_info.name == "Join group"]
    names[0].click_input()
    bo.wait(seen, lambda d: d.get("can_send") and d.get("joined_count", 0) >= 2, 60)
    bo.ask("send_group_message", group_id=group, text="Who is in?", client_token=token())
    find(text="Who is in?", seconds=60)
    click("composer")
    screen.typed("Me")
    keyboard.send_keys("{ENTER}")
    bo.wait(seen, lambda d: any(m.get("text") == "Me" for m in d.get("messages", [])), 60)
    time.sleep(1)
    shot("group")
    cy.stop()
    return "messages both ways"


@step("starts with Windows")
def _():
    def entry():
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Run") as key:
            try:
                return winreg.QueryValueEx(key, "SZ Chat")[0].split("\\")[-1]
            except FileNotFoundError:
                return None
    seen = [entry()]
    click("menu")
    for _ in range(2):
        click("startWithWindows")
        time.sleep(0.5)
        seen.append(entry())
    click("closeProfile")
    return seen


@step("code in a picture")
def _():
    picture = work / "code.png"
    qrcode.make(bo.views[box]["footer"]["friends_id"]).save(str(picture))
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -LiteralPath $env:CLIP"],
                   env=dict(os.environ, CLIP=str(picture)), check=True)
    click("scan")
    time.sleep(1)
    shot("scan")
    click("scanPaste")
    time.sleep(3)
    shot("scanned")
    keyboard.send_keys("{ESC}")
    return "see the picture"


@step("reply from a notification")
def _():
    screen.window().close()
    time.sleep(9)
    bo.ask("send_message", conversation_id=chat, client_token=token(), text="Tea or coffee?")
    until = time.monotonic() + 20
    toast = None
    while time.monotonic() < until and not toast:
        toast = next((w for w in Desktop(backend="uia").windows() if "Tea or coffee" in json.dumps([c.element_info.name for c in w.descendants()])
                      and "SZ Chat" != w.window_text()), None)
    shot("toast")
    [w for w in toast.descendants(control_type="Edit")][0].click_input()
    screen.typed("Tea")
    [w for w in toast.descendants(control_type="Button") if w.element_info.name == "Send"][0].click_input()
    bo.wait(view, lambda d: any(i.get("text") == "Tea" or '"Tea"' in json.dumps(i) for i in d["items"]), 40)
    return "Bo got it"


@step("small notebook screen")
def _():
    subprocess.run([app, "--quit"], timeout=20)
    time.sleep(3)
    left = subprocess.run(["tasklist"], capture_output=True, text=True, errors="replace").stdout
    subprocess.Popen([app], env=dict(os.environ, QT_SCALE_FACTOR="1.5"))
    time.sleep(6)
    shot("scaled")
    screen.chat("Bo Lindgren")
    time.sleep(1)
    shot("scaled-chat")
    subprocess.run([app, "--quit"], timeout=20)
    time.sleep(3)
    subprocess.Popen([app])
    time.sleep(5)
    return "quit left " + str(left.count("SZ Chat.exe") + left.count("szchat-helper.exe")) + " processes (Bo's helper is one)"


print("failed:", failed)
bo.stop()
