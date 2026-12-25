"""Two numbers, on a linked app's tab and on a folder: what notifies, and in gray what is muted. And large emoji.

new69.py <new installer> <helper> <folder>"""

import dataclasses
import os
import sys
import pathlib

given = list(sys.argv)
source = pathlib.Path(__file__).with_name("needs.py").read_text(encoding="utf-8")
exec(compile(source[:source.index("taps, asked = [], store.asked")], "needs.py", "exec"))
from connector import Media
from PIL import Image, ImageDraw
from pywinauto import keyboard, mouse
from screen import parts

failed = []


def say(*words):
    print(f"RESULT [{time.monotonic() - began:5.1f}]", *words, flush=True)


def names():
    return [w.element_info.name or "" for w in parts() if w.is_visible()]


def step(what):
    def run(work):
        try:
            work()
        except Exception:
            import traceback
            failed.append(what)
            print("FAILED", what, flush=True)
            traceback.print_exc()
            shot("failed")
    return run


def frames(color, count):
    made = []
    for number in range(count):
        frame = Image.new("RGBA", (320, 320), (0, 0, 0, 0))
        ImageDraw.Draw(frame).ellipse((20 + number * 22, 60, 160 + number * 22, 200), fill=color)
        made.append(frame)
    return made


def everywhere():
    """The panel is a window of its own."""
    from pywinauto import Desktop
    own = screen.window().element_info.process_id
    return [part for top in Desktop(backend="uia").windows(process=own) for part in [top, *top.descendants()]]


def there(name):
    return [w for w in everywhere() if (w.element_info.automation_id or "").split(".")[-1].startswith(name) and w.is_visible()]


def tab():
    return [w.element_info.name for w in parts(control_type="TabItem") if w.is_visible()]


def rows():
    edge = screen.window().element_info.rectangle.left
    return [w for w in parts(control_type="Button") if w.is_visible() and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200]


def look(when):
    time.sleep(3)
    shot(when.replace(" ", "-"))
    say(when + ": tabs", tab(), "rows", [w.element_info.name for w in rows()])


def publish(thread, key, text):
    app.publish(thread, key, thread=thread, sender="Mei", sender_id="mei", group=True, can_reply=True, text=text, message_timestamp_ms=int(time.time() * 1000))


def mute(name):
    next(w for w in rows() if name in w.element_info.name).click_input(button="right", coords=(90, 20))
    time.sleep(1)
    next(w for w in parts(control_type="MenuItem") if w.is_visible() and w.element_info.name.startswith("Mute")).click_input()
    time.sleep(1)
    for item in everywhere():
        if item.element_info.control_type == "MenuItem" and item.element_info.name == "Always" and item.is_visible():
            item.click_input()
            break


@step("numbers on the tab")
def _():
    for thread in ("Weekend", "Harbour", "Boats", "Garden"):
        app.thread(thread, title=thread, group=True, can_reply=True)
    threading.Thread(target=app.serve, args=(lambda action: None,), daemon=True).start()
    for thread, count in (("Weekend", 2), ("Harbour", 3), ("Boats", 1), ("Garden", 12)):
        for number in range(count):
            publish(thread, f"{thread}{number}", f"Hello {number}")
    time.sleep(8)
    look("nothing muted")
    mute("Harbour")
    look("one muted")


@step("numbers on a folder")
def _():
    click(text="New folder")
    time.sleep(1)
    click("folderName")
    screen.typed("Fun")
    shot("new-folder")
    for name in ("Harbour", "Garden"):
        click(text=name, kind="ListItem")
        keyboard.send_keys("{SPACE}")
        time.sleep(0.4)
    shot("chosen")
    click("saveFolder")
    look("folder with both")
    mute("Garden") if any(w.element_info.name.startswith("Garden") for w in rows()) else mute("Fun")
    look("folder muted")


@step("large emoji")
def _():
    app.thread("Smile", title="Smile", group=True, can_reply=True)
    for number, text in enumerate(("\u2764\ufe0f", "\U0001F44D\U0001F3FD", "\U0001F468\u200D\U0001F469\u200D\U0001F467", "\U0001F1EB\U0001F1F7",
                                   "\U0001F600\U0001F389\U0001F680", "\U0001F600\U0001F389\U0001F680\U0001F34E", "ok \U0001F600", "\u2661", "12")):
        publish("Smile", f"s{number}", text)
        time.sleep(0.3)
    time.sleep(3)
    next(w for w in rows() if w.element_info.name.startswith("Smile")).click_input(coords=(90, 20))
    time.sleep(3)
    shot("emoji")
    say("large:", [(w.element_info.name, str(w.element_info.rectangle)) for w in there("largeEmoji")])
    click("composer")
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value $env:CLIP"], env=dict(os.environ, CLIP="\U0001F389\u2764\ufe0f"), check=True)
    keyboard.send_keys("^v{ENTER}")
    time.sleep(4)
    shot("emoji-sent")
    say("large:", [(w.element_info.name, str(w.element_info.rectangle)) for w in there("largeEmoji")])


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
