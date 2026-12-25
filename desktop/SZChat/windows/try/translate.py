"""What came with 52: the menu, free translation through our server, and deleting a chat.

translate.py <published installer> <new installer> <helper> <folder>"""

import os
import pathlib
import secrets
import subprocess
import threading
import sys
import time
import traceback
from http.server import BaseHTTPRequestHandler, HTTPServer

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
            for _ in range(3):
                keyboard.send_keys("{ESC}")
                time.sleep(0.7)
            if not there("composer"):
                screen.chat("Bo Lindgren")
    return run


SENTENCE = "Das Wetter ist heute sehr schön und wir gehen an den Hafen."
LONG = ("昨天下午我和两个同事一起去看了新的仓库，那里比我们想象的大得多，不过屋顶有一处漏水，需要在下个月之前修好。"
        "房东说他会找人来看，但是没有告诉我们具体的时间，所以我建议先自己拍照片，把问题写清楚，然后发给他。"
        "另外，靠窗的那一排货架太旧了，不能再放重的东西，我们最好换成新的，价格我已经问过，大约三千块钱。"
        "搬家的日子还没有定，如果大家都同意，我想选在周末，这样不会影响平时的工作，也比较容易找到停车的地方。"
        "请你看一下这些安排有没有问题，有别的想法也可以直接告诉我，我们星期五开会的时候再一起决定，谢谢。")
HOSTS = pathlib.Path(r"C:\Windows\System32\drivers\etc\hosts")
asking = lambda d: [r for r in d.get("rows", []) + d.get("requests", []) for a in r.get("actions", []) if a.get("action") == "accept_request"]
bo = Peer(helper, work, "bo")
bo.ask("set_name", name="Bo Lindgren")


def friends():
    global chat
    box = bo.sub("list")
    click("addFriends")
    click("friendsId")
    paste(bo.friends_id())
    keyboard.send_keys("{ENTER}")
    chat = asking(bo.wait(box, asking, 120))[-1]["conversation_id"]
    bo.ask("accept_request", conversation_id=chat)
    time.sleep(4)
    click("closeAdd")
    screen.chat("Bo Lindgren")


def write(text):
    bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text=text)


def bubble(start):
    until = time.monotonic() + 30
    while time.monotonic() < until:
        edge = screen.window().element_info.rectangle.left
        lines = [w for w in parts(control_type="Text") if (w.element_info.name or "").startswith(start) and w.element_info.rectangle.left > edge + 330]
        if lines:
            return lines[-1]
        time.sleep(0.4)
    raise TimeoutError(start)


def names():
    return [w.element_info.name or "" for w in parts() if w.is_visible()]


def translate(start):
    bubble(start).click_input(button="right", coords=(12, 8))
    time.sleep(0.8)
    click(text="Translate", kind="MenuItem")


def until(words, seconds):
    began, seen = time.monotonic(), []
    while time.monotonic() - began < seconds:
        for name in names():
            for word in words:
                if word in name:
                    return round(time.monotonic() - began, 1), name[:200]
        time.sleep(0.4)
    return None


ENDS = ["Translated automatically", "Couldn", "Too many translations", "all for today", "too long to translate", "Try again"]
print("installed", subprocess.run([str(new), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode, flush=True)
start()
time.sleep(8)
friends()


@step("menu")
def _():
    screen.press("menu")
    time.sleep(1)
    shot("menu")
    say("in the menu:", [n for n in names() if n in ("My profile", "New group", "Contacts", "Devices", "Settings", "Night mode")])
    screen.press("night")
    time.sleep(1)
    shot("night")
    screen.press("night")
    screen.press("menuSettings")
    time.sleep(1.5)
    shot("settings")
    say("Appearance in Settings:", any("Appearance" in n for n in names()))
    click("cancelMesh")
    screen.chat("Bo Lindgren")


@step("one message")
def _():
    write(SENTENCE)
    bubble("Das Wetter")
    time.sleep(1)
    shot("bar")
    translate("Das Wetter")
    time.sleep(1.5)
    shot("question")
    say("question:", [w.element_info.name for w in screen.window().descendants(control_type="Text") if "server" in (w.element_info.name or "")])
    [b for b in parts(control_type="Button") if b.element_info.name == "Translate"][-1].click_input()
    say("German:", until(ENDS, 60))
    shot("translated")


@step("a long message, and the chat meanwhile")
def _():
    write(LONG)
    bubble("昨天下午")
    time.sleep(1)
    translate("昨天下午")
    time.sleep(2)
    shot("long-waiting")
    say("waiting:", [n for n in names() if "Translating" in n])
    click("composer")
    typed("Written while it translates")
    keyboard.send_keys("{ENTER}")
    sent = time.monotonic()
    view = bo.ask("open_conversation", conversation_id=chat)["subscription"]
    bo.wait(view, lambda d: "Written while it translates" in str(d), 30)
    say("Bo had my message after", round(time.monotonic() - sent, 1), "s; still translating:", any("Translating" in n for n in names()))
    began = time.monotonic()
    while time.monotonic() - began < 120 and any("Translating" in n for n in names()):
        time.sleep(1)
    say("the long one took", round(time.monotonic() - sent + 3), "s more or less")
    shot("long-translated")


@step("server away")
def _():
    kept = HOSTS.read_text()
    try:
        HOSTS.write_text(kept + "\n127.0.0.1 friends-iroh.numberslabs.com\n")
        subprocess.run(["ipconfig", "/flushdns"], stdout=subprocess.DEVNULL)
        time.sleep(1)
        write("Wo ist der Schlüssel für das Lager?")
        bubble("Wo ist")
        time.sleep(1)
        translate("Wo ist")
        say("server away:", until(["Couldn"], 60))
        shot("away")
    finally:
        HOSTS.write_text(kept)
        subprocess.run(["ipconfig", "/flushdns"], stdout=subprocess.DEVNULL)
    time.sleep(2)
    click(text="Try again")
    time.sleep(1)
    say("again, with the server:", until(["Where"], 60))
    shot("again")


@step("too long")
def _():
    write("更" + LONG * 4)
    bubble("更昨天下午")
    time.sleep(1)
    bubble("更昨天下午")
    keyboard.send_keys("{PGDN}")
    shot("too-long-before")
    item = bubble("更昨天下午")
    box, area = item.element_info.rectangle, screen.window().element_info.rectangle
    screen.mouse.click("right", (box.left + 40, max(box.top + 10, area.top + 200)))
    time.sleep(1)
    click(text="Translate", kind="MenuItem")
    say("too long:", until(["too long to translate"], 20))
    shot("too-long")


@step("whole chat")
def _():
    say("bar:", [n for n in names() if n.startswith("Translate to") or n.startswith("Show original")])
    if there("translateTurn") and find("translateTurn").element_info.name.startswith("Translate to"):
        click("translateTurn")
        time.sleep(1)
        shot("bar-menu")
        click(text="All messages", kind="MenuItem")
        write("Morgen kommt der Lieferwagen um neun Uhr.")
        say("a new one by itself:", until(["Tomorrow", "tomorrow"], 60))
        shot("whole-chat")


@step("settings of translation")
def _():
    click("menu")
    click("translationSettings")
    time.sleep(1)
    shot("translation")
    say("names a Mac:", [n for n in names() if "Mac" in n])
    say("on:", find("translateMessages").get_toggle_state() == 1)
    if find("translateMessages").get_toggle_state() != 1:
        click("translateMessages")
        time.sleep(1)
        shot("translation-on")
        say("first choice:", find("translateEngine").window_text(), find("translateEngine").texts())
    find("translateEngine").select("OpenRouter")
    time.sleep(0.6)
    click("translateKey")
    typed("not-a-real-key")
    click("translateModel")
    keyboard.send_keys("^a")
    typed("openai/gpt-4.1-mini")
    shot("openrouter")
    say("names a Mac:", [n for n in names() if "Mac" in n])
    click("saveTranslation")
    time.sleep(1)
    [b for b in parts(control_type="Button") if b.element_info.name == "Use OpenRouter"][0].click_input()
    time.sleep(2)
    click("translationSettings")
    time.sleep(1)
    say("on after the key:", find("translateMessages").get_toggle_state() == 1, find("translateEngine").window_text())
    shot("after-key")
    click("forgetTranslateKey")
    click("cancelTranslation")
    keyboard.send_keys("{ESC}")


@step("a group takes no files yet")
def _():
    global cy
    cy = Peer(helper, work, "cy")
    cy.ask("set_name", name="Cy Lindgren")
    box = cy.sub("list")
    click("addFriends")
    click("friendsId")
    keyboard.send_keys("^a")
    paste(cy.friends_id())
    keyboard.send_keys("{ENTER}")
    cy.ask("accept_request", conversation_id=asking(cy.wait(box, asking, 120))[0]["conversation_id"])
    time.sleep(6)
    click("closeAdd")
    screen.chat("Bo Lindgren")
    say("with a friend: paper clip", bool(there("attach")), "microphone", bool(there("recordVoice")))
    click("newGroup")
    click("groupName")
    typed("Harbour")
    for name in ("Bo Lindgren", "Cy Lindgren"):
        click(text=name, kind="ListItem")
        keyboard.send_keys("{SPACE}")
    click("create_group")
    time.sleep(3)
    screen.chat("Harbour")
    time.sleep(2)
    say("in a group: paper clip", bool(there("attach")), "microphone", bool(there("recordVoice")))
    shot("group")


@step("delete the chat")
def _():
    screen.chat("Bo Lindgren")
    row = [w for w in parts() if (w.element_info.name or "").startswith("Bo Lindgren") and 0 < w.element_info.rectangle.left - screen.window().element_info.rectangle.left < 200][0]
    row.click_input(button="right")
    time.sleep(0.8)
    click(text="Delete chat", kind="MenuItem")
    time.sleep(1)
    shot("delete-asked")
    say("buttons:", [b.element_info.name for b in parts(control_type="Button") if b.is_visible()][-6:])
    [b for b in parts(control_type="Button") if (b.element_info.name or "").startswith("Delete")][-1].click_input()
    time.sleep(2)
    shot("deleted")
    say("still in the list:", any(n.startswith("Bo Lindgren") for n in names()))
    write("Hello again")
    time.sleep(6)
    shot("back")
    say("back with a new message:", any(n.startswith("Bo Lindgren") for n in names()), "; old ones too:", any("Das Wetter" in n for n in names()))


# A server of our own that says no, for the two answers the real one gives only after many translations.
class No(BaseHTTPRequestHandler):
    answers = [(429, "busy", 60), (429, "day", 40000)]

    def do_POST(self):
        self.rfile.read(int(self.headers.get("Content-Length") or 0))
        status, error, wait = No.answers[0] if len(No.answers) == 1 else No.answers.pop(0)
        said = ('{"error":"%s"}' % error).encode()
        self.send_response(status)
        self.send_header("Retry-After", str(wait))
        self.send_header("Content-Length", str(len(said)))
        self.end_headers()
        self.wfile.write(said)

    def log_message(self, *_):
        pass


@step("busy, and the day used up")
def _():
    leave()
    # Only the app's own helper: Bo has one too.
    subprocess.run(["powershell", "-NoProfile", "-Command",
                    "Get-Process szchat-helper | Where-Object Path -like '*Programs*SZ Chat*' | Stop-Process -Force"])
    time.sleep(2)
    server = HTTPServer(("127.0.0.1", 8765), No)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    (work / "state").mkdir()
    os.environ.update(SZFRIENDS_STATE_DIR=str(work / "state"), SZFRIENDS_TEST_TRANSLATE_HOST="http://127.0.0.1:8765",
                      SZFRIENDS_TEST_TRANSLATE_KEY="QUfghurvMNusMPKP6BK_VqNJf86q-hcdJcf5pt2P9Ds")
    start()
    time.sleep(8)
    friends()
    write(SENTENCE)
    bubble("Das Wetter")
    time.sleep(1)
    translate("Das Wetter")
    time.sleep(1.5)
    [b for b in parts(control_type="Button") if b.element_info.name == "Translate"][-1].click_input()
    say("busy:", until(["Too many", "Couldn", "all for today"], 40))
    shot("busy")
    write("Wo ist der Schlüssel für das Lager?")
    bubble("Wo ist")
    time.sleep(1)
    translate("Wo ist")
    say("day:", until(["all for today"], 40))
    shot("day")


bo.stop()
say("FAILED: " + ", ".join(failed) if failed else "all steps done")
