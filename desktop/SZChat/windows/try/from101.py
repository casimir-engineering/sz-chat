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
from pywinauto import Desktop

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
    ui(screen.click, text="Test message for the emoji picker", seconds=60, button="right")
    ui(screen.click, text="More reactions", kind="MenuItem")

    def picker():
        return next((window for window in Desktop(backend="uia").windows() if window.window_text() == "React"), None)

    dialog = until(picker)
    assert any("Type or paste one emoji" in (item.element_info.name or "") for item in dialog.descendants())
    assert any((item.element_info.name or "").startswith("React with ") for item in dialog.descendants(control_type="Button"))
    next(item for item in dialog.descendants(control_type="Button") if item.element_info.name == "Cancel").click_input()
    assert until(lambda: not picker())
    print("Expanded reaction picker opened and cancelled", flush=True)
finally:
    if "scope" in globals() and "running" in scope:
        scope["running"].close()
    subprocess.run([str(exe), "--quit"], timeout=60)
