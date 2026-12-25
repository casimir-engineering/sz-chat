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
from PIL import Image
from pywinauto import Desktop, keyboard, mouse

import screen
from peer import Peer
from screen import click, find, shot

work = pathlib.Path(sys.argv[2]).resolve()
app = os.path.join(os.environ["LOCALAPPDATA"], "Programs", "SZ Chat", "SZ Chat.exe")
bo = Peer(pathlib.Path(sys.argv[1]).resolve(), work, "bo")
failed = []


def step(name):
    if sys.argv[3:4] == ["compare"] and not any(name.startswith(part) for part in sys.argv[4:]):
        return lambda check: None
    def run(check):
        try:
            print(name + ":", check(), flush=True)
        except Exception as error:
            failed.append(name)
            print(name, "FAILED", type(error).__name__, str(error)[:300], flush=True)
            shot("failed-" + name.split()[0])
            keyboard.send_keys("{ESC}")
        if os.environ.get("PROBE"):
            from toast import probe
            probe(name)
    return run


def find_quietly(name):
    return [w for w in screen.window().descendants() if (w.element_info.automation_id or "").split(".")[-1] == name and w.is_visible()]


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
    click(text="Edit", kind="MenuItem")
    time.sleep(1)
    keyboard.send_keys("^a")
    screen.typed("Lunch at one")
    keyboard.send_keys("{ENTER}")
    bo.wait(view, data("Lunch at one"), 60)
    time.sleep(1)
    shot("edited")
    click(text="Lunch at one", button="right")
    click(text="Delete for everyone", kind="MenuItem")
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
    colors = (20, 90, 220), (240, 120, 30)
    bo.ask("change_group", group_id=group, picture=screen.choice(screen.photo(*colors)))
    there = screen.shows(*colors)
    shot("group")
    cy.stop()
    return "messages both ways; the group's picture is on the screen: " + str(there)


@step("own group with a picture")
def _():
    colors = (200, 20, 120), (20, 170, 160)
    file = work / "wide.png"
    screen.photo(*colors, wide=600).save(file)
    click("newGroup")
    click("groupName")
    screen.typed("Harbour")
    for name in ("Bo Lindgren", "Dora Quist"):
        click(text=name, kind="ListItem")
        keyboard.send_keys("{SPACE}")
    time.sleep(0.5)
    shot("new-group")
    click("create_group")
    time.sleep(3)
    screen.chat("Harbour")
    click("members")
    time.sleep(1)
    shot("group-info")
    click("groupPicture")
    time.sleep(1)
    shot("picture-dialog")
    click("choosePhoto")
    time.sleep(2)
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value $env:CLIP"], env=dict(os.environ, CLIP=str(file)), check=True)
    keyboard.send_keys("^v{ENTER}")
    time.sleep(2)
    shot("group-picture-chosen")
    click("usePicture")
    time.sleep(2)
    click("infoBack")
    there = screen.shows(*colors)
    shot("own-group")
    return "its picture is on the screen: " + str(there)


@step("folder with an icon")
def _():
    row = find(text="Folder, Work", kind="Button").element_info.rectangle
    mouse.click("left", (row.left + 40, (row.top + row.bottom) // 2))
    time.sleep(1)
    shot("folder")
    click("folderPicture")
    time.sleep(1)

    icons = [w for w in screen.window().descendants(control_type="RadioButton") if "icon-" in w.element_info.automation_id]
    box = icons[7].element_info.rectangle
    mouse.click("left", ((box.left + box.right) // 2, (box.top + box.bottom) // 2))
    time.sleep(1)
    shot("folder-icon")
    click("usePicture")
    time.sleep(1)
    if find_quietly("saveFolder"):
        click("saveFolder")
    time.sleep(2)
    if find_quietly("closeFolder"):
        click("closeFolder")
    shot("folder-with-icon")
    return f"{len(icons)} icons, see the picture"


def row(name):
    box = [w for w in screen.window().descendants(control_type="Button") if w.element_info.name.startswith(name) and "info" not in w.element_info.name][0].element_info.rectangle
    return box, (box.top + box.bottom) // 2


@step("a friend's page")
def _():
    box, middle = row("Bo Lindgren,")
    mouse.click("left", (box.left + 40, middle))
    time.sleep(1.5)
    shot("friend")
    names = [b.element_info.name for b in find("friendInfo").descendants() if b.element_info.control_type in ("Button", "CheckBox") and b.element_info.name]
    codes = [n for n in names if any(w in n for w in ("Verify", "Compare", "code"))]
    if codes:
        click(text=codes[0])
        time.sleep(1.5)
        shot("friend-code")
    mouse.scroll(((box.right + 400), middle + 150), -20)
    time.sleep(1)
    shot("friend-below")
    click("infoBack")
    return names


@step("archive and back")
def _():
    box, middle = row("Bo Lindgren,")
    mouse.click("right", (box.left + 150, middle))
    time.sleep(0.6)
    shot("row-menu")
    click(text="Archive", kind="MenuItem")
    time.sleep(1)
    line = find(text="Archived chats", kind="Button").element_info.name
    shot("archived")
    click(text="Archived chats", kind="Button")
    time.sleep(1)
    shot("in-archive")
    box, middle = row("Bo Lindgren,")
    mouse.click("right", (box.left + 150, middle))
    time.sleep(0.6)
    click(text="Unarchive", kind="MenuItem")
    time.sleep(1)
    if find_quietly("closeFolder"):
        click("closeFolder")
    time.sleep(1)
    row("Bo Lindgren,")
    return line


@step("paste a picture")
def _():
    screen.chat("Bo Lindgren")
    file = work / "pasted.png"
    Image.effect_mandelbrot((900, 600), (-2, -1.2, 1, 1.2), 90).convert("RGB").save(file)
    subprocess.run(["powershell", "-NoProfile", "-STA", "-Command", "Add-Type -AssemblyName System.Windows.Forms, System.Drawing; "
                    "[Windows.Forms.Clipboard]::SetImage([Drawing.Image]::FromFile($env:CLIP))"], env=dict(os.environ, CLIP=str(file)), check=True)
    offers = lambda d: [i for i in d.get("items", []) if i.get("transfer_id")]
    before = len(offers(bo.views[view]))
    click("composer")
    keyboard.send_keys("^v")
    time.sleep(1.5)
    shot("pasted")
    keyboard.send_keys("{ENTER}")
    bo.wait(view, lambda d: len(offers(d)) > before, 60)
    time.sleep(1)
    shot("pasted-sent")
    return "Bo has it: " + json.dumps(offers(bo.views[view])[-1], ensure_ascii=False)[:200]


@step("translation settings")
def _():
    kept = lambda: "OpenRouter" in subprocess.run(["cmdkey", "/list"], capture_output=True, text=True, errors="replace").stdout
    click("menu")
    click("translationSettings")
    time.sleep(1)
    shot("translation")
    click("translateMessages")
    time.sleep(1)
    shot("translation-on")
    if "SZ Chat" in find("translateEngine").window_text() or screen.parts(control_type="ComboBox"):
        find("translateEngine").select("OpenRouter")
        time.sleep(1)
        shot("translation-openrouter")
    click("translateKey")
    screen.typed("not-a-real-key")
    click("translateModel")
    screen.typed("openai/gpt-4.1-mini")
    click("saveTranslation")
    time.sleep(1)
    shot("translation-asked")
    [b for b in screen.window().descendants(control_type="Button") if b.element_info.name == "Use OpenRouter"][0].click_input()
    time.sleep(2)
    saved = kept()
    click("translationSettings")
    time.sleep(1)
    shot("translation-saved")
    print("RESULT translation is on after the key:", find("translateMessages").get_toggle_state() == 1, flush=True)
    click("forgetTranslateKey")
    time.sleep(1)
    after = kept()
    click("cancelTranslation")
    click("closeProfile")
    return f"key kept in Windows: {saved}, after Forget key: {after}"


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


def compared():
    """SZ Chat's own notification, and another program's: with SZ Chat, without it, and with Windows' part started anew."""
    from _ctypes import COMError
    from toast import another, answer, press
    fine = True

    def look(who, when, text, word):
        nonlocal fine
        try:
            toast, took = answer(who, text, word)
        except (COMError, TimeoutError) as error:
            took = 0
            print("  " + type(error).__name__, flush=True)
        else:
            press(toast, "Send" if took else "Move this notification")
        fine = fine and bool(took)
        print(f"RESULT {when}: {who} took it: {bool(took)}", flush=True)
        time.sleep(3)

    if screen.windows():
        screen.window().close()
    time.sleep(9)
    for turn in (1, 2):
        bo.ask("send_message", conversation_id=chat, client_token=token(), text=f"Tea or coffee {turn}?")
        look("ours", "SZ Chat runs", f"Tea or coffee {turn}?", "Tea")
        another(f"Milk or sugar {turn}?")
        look("another", "SZ Chat runs", f"Milk or sugar {turn}?", "Milk")
    if fine:
        return
    subprocess.run([app, "--quit"], timeout=20)
    time.sleep(4)
    another("Milk or honey?")
    look("another", "SZ Chat has quit", "Milk or honey?", "Milk")
    subprocess.run(["taskkill", "/F", "/IM", "ShellExperienceHost.exe"], capture_output=True)
    time.sleep(6)
    another("Milk or cream?")
    look("another", "Windows' notifications started anew", "Milk or cream?", "Milk")


if sys.argv[3:4] == ["compare"]:
    compared()
    bo.stop()
    raise SystemExit


@step("reply from a notification")
def _():
    screen.window().close()
    time.sleep(9)
    bo.ask("send_message", conversation_id=chat, client_token=token(), text="Tea or coffee?")
    toast = screen.toast("Tea or coffee")
    shot("toast")
    field = toast.descendants(control_type="Edit")[0]
    for _ in range(4):
        field.click_input()
        time.sleep(1)
        screen.typed("Tea")
        # A slow computer shows the letters one after the other.
        until = time.monotonic() + 6
        while "Tea" not in (field.get_value() or "") and time.monotonic() < until:
            time.sleep(0.2)
        if field.get_value():
            print("  the field has:", field.get_value(), "after", round(time.monotonic() - until + 6, 1), "s", flush=True)
            break
        shot("typed-nothing")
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
