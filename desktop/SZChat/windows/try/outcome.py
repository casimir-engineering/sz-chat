"""What stands at a message to a linked app: while its app doesn't know the outcome yet, once it went out, and when it didn't.

outcome.py <new installer> <helper> <folder>"""

import os
import pathlib

source = pathlib.Path(__file__).with_name("apps.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("the menu of the tab")')], "apps.py", "exec"))
from pywinauto import keyboard

got = {}


def handle(action):
    if action.kind == "message":
        got[action.text] = action
        app.finish(action, "submitted" if "later" in action.text else "sent", message_id="own-" + action.reply_id if "later" not in action.text else None)


threading.Thread(target=app.serve, args=(handle,), daemon=True).start()


def wait(check, seconds):
    began = time.monotonic()
    while time.monotonic() - began < seconds:
        if check():
            return round(time.monotonic() - began, 1)
        time.sleep(0.2)
    return None


def write(text):
    click("composer")
    screen.typed(text)
    keyboard.send_keys("{ENTER}")
    print("handed over after", wait(lambda: text in got, 30), flush=True)
    time.sleep(3)


def stands(text):
    edge = screen.window().element_info.rectangle.left + 330
    return [w.element_info.name for w in parts() if w.is_visible() and w.element_info.rectangle.left > edge and (text in (w.element_info.name or "") or (w.element_info.name or "") in ("Not sent", "Try again", "Sending…"))]


@step("the outcomes")
def _():
    tell("Hello again")
    screen.chat("Weekend")
    write("This one is known at once")
    shot("sent")
    say("sent:", stands("known at once"))
    write("This one is known later")
    shot("not-known-yet")
    say("not known yet:", stands("known later"))
    app.finish(got["This one is known later"], "sent", message_id="own-later")
    time.sleep(4)
    shot("then-sent")
    say("then sent:", stands("known later"))
    write("This one fails later")
    app.finish(got["This one fails later"], "failed")
    time.sleep(4)
    shot("then-failed")
    say("then failed:", stands("fails later"))


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
