"""What stands at a message to a linked app: while its app doesn't know the outcome yet, once it went out, and when it didn't.

outcome.py <new installer> <helper> <folder>"""

import os
import pathlib

source = pathlib.Path(__file__).with_name("apps.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("the menu of the tab")')], "apps.py", "exec"))
from pywinauto import keyboard

got = {}


def own(text, name):
    app.publish("room", name, thread="Weekend 周末", sender="Me", group=True, can_reply=True, from_me=True, text=text,
                message_timestamp_ms=int(time.time() * 1000))


def handle(action):
    if action.kind == "message":
        status = "failed" if "fails" in action.text else "submitted" if "later" in action.text else "sent"
        app.finish(action, status, message_id=None if status == "failed" else "own-" + action.reply_id)
        got[action.text] = action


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


def expect(what, text, right):
    seen = stands(text)
    say(what, seen)
    if not right(seen):
        failed.append(what)


def went(seen):
    return any(", sent" in name for name in seen) and "Not sent" not in seen


@step("the outcomes")
def _():
    tell("Hello again")
    own("Written in the app itself", "own-first")  # this app passes on what the person writes there
    time.sleep(4)
    screen.chat("Weekend")
    write("This one is known at once")
    shot("known-at-once")
    expect("known at once:", "known at once", went)
    write("This one is known later")
    shot("not-known-yet")
    expect("not known yet:", "known later", lambda seen: seen and not went(seen) and "Not sent" not in seen)
    own("This one is known later", "own-" + got["This one is known later"].reply_id)
    time.sleep(4)
    shot("then-sent")
    expect("then sent:", "known later", went)
    write("This one fails")
    shot("failed-one")
    expect("failed:", "This one fails", lambda seen: "Not sent" in seen or any("ot sent" in name for name in seen))


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(1 if failed else 0)
