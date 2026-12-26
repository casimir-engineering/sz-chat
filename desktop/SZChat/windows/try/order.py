"""Messages of a linked app that come in another order than they were written, also two of the same second, and one's own between them.

order.py <new installer> <helper> <folder>"""

import os
import pathlib

source = pathlib.Path(__file__).with_name("apps.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("the menu of the tab")')], "apps.py", "exec"))
from pywinauto import keyboard

got = []


def handle(action):
    if action.kind == "message":
        got.append(action.text)
        app.finish(action, "sent", message_id="own-" + action.reply_id)


threading.Thread(target=app.serve, args=(handle,), daemon=True).start()
base_ = int(time.time()) * 1000 - 60_000


def put(key, text, ms):
    app.publish("room", key, thread="Weekend 周末", sender="Mei", sender_id="mei", group=True, can_reply=True, text=text, message_timestamp_ms=ms)


def seen():
    """The words of the chat from top to bottom."""
    edge = screen.window().element_info.rectangle.left + 330
    found = {w.element_info.rectangle.top: w.element_info.name for w in parts(control_type="Text") if w.is_visible() and w.element_info.rectangle.left > edge
             and (w.element_info.name or "").split(" ")[0] in ("One", "Two", "Three", "Four", "Mine", "After")}
    return [found[top].split(" ")[0] for top in sorted(found)]


@step("another order")
def _():
    screen.chat("Weekend")
    put("c", "Three, written last", base_ + 5000)
    time.sleep(2)
    put("a", "One, written first", base_)
    put("b", "Two, in the same second", base_)
    time.sleep(6)
    shot("three")
    say("One Two Three:", seen())
    click("composer")
    screen.typed("Mine, from here")
    keyboard.send_keys("{ENTER}")
    time.sleep(5)
    put("d", "Four, written before mine and here after it", base_ + 9000)
    time.sleep(1)
    put("e", "After mine", int(time.time() * 1000) + 1000)
    time.sleep(5)
    shot("mine")
    say("One Two Three Four Mine After:", seen(), "the app got:", got)


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
