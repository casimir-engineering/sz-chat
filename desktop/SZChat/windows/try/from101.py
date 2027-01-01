"""Upgrade a clean Windows runner from 101 and open a reaction picker in a synthetic chat."""

import contextlib
import hashlib
import os
import pathlib
import sqlite3
import subprocess
import sys
import time

import screen
from _ctypes import COMError
from pywinauto import Desktop, keyboard, mouse

old, new, helper, work = [pathlib.Path(arg).resolve() for arg in sys.argv[1:5]]
profile = pathlib.Path(os.environ["LOCALAPPDATA"]) / "SZChat" / "Friends" / "friends.sqlite"
exe = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat" / "SZ Chat.exe"
assert os.getenv("GITHUB_ACTIONS") == "true" and not profile.exists() and not exe.exists()
assert hashlib.sha256(old.read_bytes()).hexdigest() == "7a4e249a5cfa1908a2aa0dc5f56835abbb580062856ed3c1da7680f9549715bf"


def until(check, timeout=60):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if result := check():
            return result
        time.sleep(0.3)
    raise TimeoutError("Expected state was not reached")


def identity():
    try:
        with contextlib.closing(sqlite3.connect(profile.as_uri() + "?mode=ro", uri=True)) as db:
            row = db.execute("SELECT friends_id FROM profile WHERE friends_id_state > 0").fetchone()
            return row and row[0]
    except sqlite3.OperationalError:
        return None


def ui(action, *args, **kwargs):
    with open(os.devnull, "w") as silent, contextlib.redirect_stdout(silent):
        return action(*args, **kwargs)


flags = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]
subprocess.run([str(old), *flags], check=True, timeout=300)
subprocess.Popen([str(exe)], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
ui(screen.click, "addFriends", seconds=60)
original = until(identity, 90)
setup = subprocess.Popen([str(new), *flags, "/UPDATE=1"])
try:
    subprocess.run([str(exe), "--quit"], timeout=60)
    assert setup.wait(timeout=300) == 0
    assert helper.read_bytes() == (exe.parent / "szchat-helper.exe").read_bytes()
    ui(screen.window, 60)
    assert until(identity) == original
    print("Existing profile retained after upgrade", flush=True)

    linked = pathlib.Path(__file__).with_name("linked.py")
    source = linked.read_text(encoding="utf-8")
    sys.argv = [str(linked), str(helper), str(work)]
    scope = {"__file__": str(linked)}
    with open(os.devnull, "w") as silent, contextlib.redirect_stdout(silent):
        exec(compile(source[:source.index('app = Connector.open(work / "demo")')], str(linked), "exec"), scope)

    app = scope["Connector"].open(work / "demo")
    app.thread("trial", title="Reaction trial", can_reply=True, features=("react",), reaction_choices="any")
    words = "Test message for the emoji picker"
    app.publish("trial", "one", thread="Reaction trial", sender="Test sender", can_reply=True,
                text=words, history=True, message_timestamp_ms=int(time.time() * 1000))
    ui(screen.chat, "Reaction trial")
    owner = ui(screen.window)
    process = owner.element_info.process_id
    desktop = Desktop(backend="uia")
    ui(screen.find, text=words, seconds=60)
    time.sleep(10)

    def matches(name="", widget_id=""):
        found = []
        for window in desktop.windows(process=process):
            try:
                for part in [window, *window.descendants()]:
                    info = part.element_info
                    by_name = name and (info.name or "").startswith(name)
                    by_id = widget_id and (info.automation_id or "").split(".")[-1] == widget_id
                    if (by_name or by_id) and part.is_visible():
                        found.append(part)
            except (COMError, KeyError):
                continue
        return found

    def picker():
        return matches("Type or paste one emoji") and (
            matches("React with 🏆") or len(matches(widget_id="reactionChoice")) > 7
        )

    def menu_coordinates():
        ui(screen.window).set_focus()
        ui(screen.click, text=words, seconds=15, button="right")
        menu = until(lambda: matches("More reactions", "reactMenu"), timeout=10)
        box = menu[-1].element_info.rectangle
        point = ((box.left + box.right) // 2, (box.top + box.bottom) // 2)
        assert box.width() > 0 and box.height() > 0
        return point

    point = menu_coordinates()
    mouse.click(coords=point)
    try:
        until(picker, timeout=8)
    except TimeoutError:
        keyboard.send_keys("{ESC}")
        point = menu_coordinates()
        mouse.move(coords=point)
        time.sleep(0.2)
        keyboard.send_keys("{ENTER}")
        try:
            until(picker, timeout=12)
        except TimeoutError:
            native = Desktop(backend="win32").windows(process=process)
            print("App window remained:", bool(native), flush=True)
            print("Synthetic message remained:", bool(matches(words)), flush=True)
            print("Reaction menu visible:", bool(matches("More reactions", "reactMenu")), flush=True)
            print("Native React window visible:", any(window.window_text() == "React" for window in native), flush=True)
            print("Custom emoji editor visible:", bool(matches("Type or paste one emoji")), flush=True)
            print("Visible reaction choices:", len(matches(widget_id="reactionChoice")), flush=True)
            raise
    cancel = until(lambda: matches(widget_id="cancelReaction") or matches("Cancel"), timeout=10)
    cancel[-1].click_input()
    until(lambda: not matches("Type or paste one emoji") and not matches(widget_id="cancelReaction"), timeout=10)
    print("Expanded reaction picker opened and cancelled", flush=True)
finally:
    if "scope" in globals() and "running" in scope:
        scope["running"].close()
    subprocess.run([str(exe), "--quit"], timeout=60)
