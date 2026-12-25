"""The number on a linked app's tab: chats that are muted don't count.

count.py <new installer> <helper> <folder>"""

import dataclasses
import os
import sys
import pathlib

given = list(sys.argv)
source = pathlib.Path(__file__).with_name("needs.py").read_text(encoding="utf-8")
exec(compile(source[:source.index("taps, asked = [], store.asked")], "needs.py", "exec"))
from connector import Media
from PIL import Image, ImageDraw
from pywinauto import mouse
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
    return [w.element_info.name for w in parts(control_type="Button") if (w.element_info.name or "").startswith("Example Chat") and w.is_visible()]


def rows():
    edge = screen.window().element_info.rectangle.left
    return [w for w in parts(control_type="Button") if w.is_visible() and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200]


@step("the number on the tab")
def _():
    for thread in ("Weekend", "Harbour"):
        app.thread(thread, title=thread, group=True, can_reply=True)
    threading.Thread(target=app.serve, args=(lambda action: None,), daemon=True).start()
    for thread, count in (("Weekend", 2), ("Harbour", 3)):
        for number in range(count):
            app.publish(thread, f"{thread}{number}", thread=thread, sender="Mei", sender_id="mei", group=True, can_reply=True, text=f"Hello {number}",
                        message_timestamp_ms=int(time.time() * 1000))
    time.sleep(6)
    shot("before")
    say("tab:", tab(), "rows:", [w.element_info.name for w in rows()])
    next(w for w in rows() if "Harbour" in w.element_info.name).click_input(button="right", coords=(90, 20))
    time.sleep(1)
    items = [w for w in parts(control_type="MenuItem") if w.is_visible()]
    say("menu:", [w.element_info.name for w in items])
    next(w for w in items if w.element_info.name.startswith("Mute")).click_input()
    time.sleep(1)
    always = [w for w in everywhere() if w.element_info.control_type == "MenuItem" and w.element_info.name == "Always" and w.is_visible()]
    if always:
        always[0].click_input()
    time.sleep(4)
    shot("muted")
    say("tab:", tab(), "rows:", [w.element_info.name for w in rows()])


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
