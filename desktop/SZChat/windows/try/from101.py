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
from pywinauto import Desktop
from pywinauto.uia_defines import NoPatternInterfaceError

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
    app.publish("trial", "one", thread="Reaction trial", sender="Test sender", can_reply=True,
                text="Test message for the emoji picker", message_timestamp_ms=int(time.time() * 1000))
    ui(screen.chat, "Reaction trial")
    process = ui(screen.window).element_info.process_id
    desktop = Desktop(backend="uia")
    ui(screen.click, text="Test message for the emoji picker", seconds=60, button="right")
    def matching(kind, name):
        try:
            for window in desktop.windows(process=process):
                for part in window.descendants(control_type=kind):
                    if (part.element_info.name or "").startswith(name) and part.is_visible():
                        return part
        except COMError:
            return None
        return None

    def picker():
        return matching("Button", "React with 🏆")

    menu = until(lambda: matching("MenuItem", "More reactions"), timeout=15)
    try:
        menu.invoke()
    except (AttributeError, COMError, NoPatternInterfaceError, NotImplementedError):
        menu.click_input()
    try:
        until(picker, timeout=8)
    except TimeoutError:
        # Some Qt builds expose a menu item without handling its automation Invoke action.
        menu = matching("MenuItem", "More reactions")
        if menu is not None:
            menu.click_input()
        try:
            until(picker, timeout=15)
        except TimeoutError:
            titles = Desktop(backend="win32").windows(process=process)
            print("Reaction menu visible:", matching("MenuItem", "More reactions") is not None, flush=True)
            print("Native React window visible:", any(window.window_text() == "React" for window in titles), flush=True)
            raise
    until(lambda: matching("Edit", "Type or paste one emoji"), timeout=10)
    until(lambda: matching("Button", "Cancel"), timeout=10).click_input()
    until(lambda: not picker(), timeout=10)
    print("Expanded reaction picker opened and cancelled", flush=True)
finally:
    if "scope" in globals() and "running" in scope:
        scope["running"].close()
    subprocess.run([str(exe), "--quit"], timeout=60)
