"""Clicking what an answer quotes, in a linked app's chat; and the person's own code on the app's tab.

quoted.py <new installer> <helper> <folder>"""

import base64
import os
import pathlib
import subprocess
import sys

subprocess.run([sys.executable, "-m", "pip", "install", "--quiet", "zxing-cpp==2.3.0"], check=True)
source = pathlib.Path(__file__).with_name("apps.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("the menu of the tab")')], "apps.py", "exec"))
import io

import zxingcpp
from connector import Media
from pywinauto import Desktop
from screen import mouse

threading.Thread(target=app.serve, args=(lambda action: app.give(action, pathlib.Path(action.media.ref).read_bytes()) if action.kind == "fetch" else None,), daemon=True).start()
clock = int(time.time() * 1000) - 3600_000


def put(key, text="", sender="Mei", **more):
    global clock
    clock += 5000
    app.publish("room", key, thread="Weekend 周末", sender=sender, sender_id=sender.lower(), group=True, can_reply=True, text=text, message_timestamp_ms=clock, **more)


def picture(name, color):
    file = work / name
    Image.new("RGB", (320, 220), color).save(file)
    return Media.of(file)


def pane():
    """The words of the messages in view, and the notes over them."""
    box = screen.window().element_info.rectangle
    return [w.element_info.name for w in parts(control_type="Text") if w.is_visible() and w.element_info.rectangle.left > box.left + 330
            and box.top + 60 < w.element_info.rectangle.top < box.bottom - 60 and w.element_info.name]


def down():
    time.sleep(0.2)
    if there_ := [w for w in parts() if (w.element_info.automation_id or "").split(".")[-1] in ("latest",) and w.is_visible()]:
        there_[0].click_input()
        time.sleep(1.5)
    else:
        box = find("composer").element_info.rectangle
        mouse.move((box.left + 100, box.top - 120))
        for _ in range(12):
            mouse.scroll(coords=(box.left + 100, box.top - 120), wheel_dist=-20)
        time.sleep(1.5)


@step("quotes")
def _():
    put("old", "The red boat leaves at nine")
    put("twice1", "See you")
    put("twice2", "See you")
    for number in range(22):
        if number == 6:  # Within the 25 messages before the answer, and out of view.
            put("red", sender="Ada", media=picture("red.png", (210, 60, 50)))
            put("afterphoto", "That was the harbour")
        put(f"fill{number}", f"Line {number} between the two, so that the first ones are out of view")
    put("a1", "I take it", quote="old")
    put("a2", "Me too", sender="Ada", quote={"text": "The red boat leaves at nine", "sender": "Mei"})
    put("a3", "Which one", quote={"text": "See you", "sender": "Mei"})
    put("a4", "Not here", quote={"text": "Nobody ever wrote these words", "sender": "Mei"})
    put("a5", "Nice colour", quote={"text": "[图片]", "sender": "Ada"})
    time.sleep(8)
    screen.chat("Weekend")
    time.sleep(3)
    shot("chat")
    quotes = [w for w in parts() if (w.element_info.name or "").startswith("In reply to")]
    say("quotes:", [w.element_info.name for w in quotes])
    for number, wanted in enumerate(("red boat leaves", "red boat leaves", "", "", "That was the harbour")):
        for _ in range(6):
            down()
            now = sorted([w for w in parts() if (w.element_info.name or "").startswith("In reply to") and w.is_visible()], key=lambda w: w.element_info.rectangle.top)[-5:]
            if len(now) == 5:
                break
        else:
            shot("few")
            print(screen.tree(150))
            say("only", len(now), "quotes in view")
            continue
        now[number].click_input()
        time.sleep(1.0)
        seen = pane()
        shot(f"quote-{number + 1}")
        told = [n for n in names() if "find that message" in n]
        say("quote", number + 1, "goes there:" if wanted else "says it isn't found:", any(wanted in n for n in seen) if wanted else bool(told), "| in view:", seen[:4], "| note:", told)
        time.sleep(3)


def give(text):
    ms = int(time.time() * 1000)
    file = io.BytesIO()
    Image.new("RGB", (128, 128), (40, 120, 220) if len(text) % 2 else (230, 90, 40)).save(file, "PNG")
    record = {"kind": "app", "source": store.source, "event_id": "icon", "timestamp_ms": ms, "app_name": "Example Chat", "icon": base64.b64encode(file.getvalue()).decode()}
    if text:
        record["contact_code"] = text
    conversation = store.devices()[0]["conversation"]
    running._job(lambda: friends_sink.send_events(running.ipc, conversation, [record]))
    time.sleep(6)


def tab():
    return [w for w in parts(control_type="TabItem") if w.is_visible() and (w.element_info.name or "").startswith("Example Chat")][0]


def everywhere():
    own = screen.window().element_info.process_id
    return [part for top in Desktop(backend="uia").windows(process=own) for part in [top, *top.descendants()]]


def read():
    from PIL import ImageGrab
    return [found.text for found in zxingcpp.read_barcodes(ImageGrab.grab())]


def menu():
    tab().click_input(button="right")
    time.sleep(1)
    return [w for w in everywhere() if w.element_info.control_type == "MenuItem" and w.is_visible()]


def note():
    tab().click_input()
    time.sleep(0.6)
    return [n for n in {w.element_info.name for w in everywhere()} if "QR code" in (n or "")]


@step("no code yet")
def _():
    say("a click says:", note())
    say("menu:", [w.element_info.name for w in menu()])
    keyboard.send_keys("{ESC}")


for name, text in (("500 bytes", ("https://example.com/" + "aB3-_~%2F" * 80)[:500]),):
    @step("code: " + name)
    def _():
        give(text)
        say(name, "a click says:", note())
        items = menu()
        shot("tab-menu")
        say("menu:", [w.element_info.name for w in items])
        next(w for w in items if w.element_info.name == "Show your QR code").click_input()
        time.sleep(1.5)
        shot("code-" + name.replace(" ", "-"))
        say("reads back:", [r == text for r in read()], "words:", [w.element_info.name for w in everywhere() if w.element_info.control_type in ("Text", "Button") and any(k in (w.element_info.name or "") for k in ("Others scan", "Your Example", "Share", "Close", "can’t be shown"))])
        say("the code as text somewhere:", any(text in (w.element_info.name or "") for w in everywhere()))
        if name == "500 bytes":
            give("")
            say("code taken away, still open:", any((w.element_info.automation_id or "").split(".")[-1] == "tabCodePicture" for w in everywhere()))
        else:
            next(w for w in everywhere() if (w.element_info.automation_id or "").split(".")[-1] == "closeTabCode").click_input()
            time.sleep(0.5)


state = pathlib.Path(os.environ["LOCALAPPDATA"])
logs = [p for p in state.rglob("*") if p.suffix.lower() in (".log", ".txt") and p.is_file() and "SZChat" in str(p)]
say("in a log:", [p.name for p in logs if b"example.com/add" in p.read_bytes()], "of", len(logs))
say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
