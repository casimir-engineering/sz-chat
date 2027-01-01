"""Upgrade a clean Windows runner from 102 and check reaction menu availability in two synthetic linked chats."""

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
from pywinauto import Desktop, keyboard

old, new, helper, work = [pathlib.Path(arg).resolve() for arg in sys.argv[1:5]]
profile = pathlib.Path(os.environ["LOCALAPPDATA"]) / "SZChat" / "Friends" / "friends.sqlite"
exe = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat" / "SZ Chat.exe"
assert os.getenv("GITHUB_ACTIONS") == "true" and not profile.exists() and not exe.exists()
assert hashlib.sha256(old.read_bytes()).hexdigest() == "df44208d388db622ddfb8d707b3dcdf9a99b9866f06d2667b466d4f7c29f8a6c"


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

    process = ui(screen.window).element_info.process_id
    desktop = Desktop(backend="uia")
    cases = [
        ("unsupported", "Chat without reactions", "Synthetic text without reactions", ()),
        ("supported", "Chat with reactions", "Synthetic text with reactions", ("react",)),
    ]

    def visible_menu_items():
        labels = set()
        for window in desktop.windows(process=process):
            try:
                for item in window.descendants():
                    info = item.element_info
                    name = info.name or ""
                    if item.is_visible() and (info.control_type == "MenuItem" or name.startswith("React with ")):
                        labels.add(name)
            except (COMError, KeyError):
                continue
        return labels

    for thread, title, words, features in cases:
        app.thread(thread, title=title, can_reply=True, features=features, reaction_choices="any")
        app.publish(thread, "one", thread=title, sender="Test sender", can_reply=True,
                    text=words, history=True, message_timestamp_ms=int(time.time() * 1000))

    for thread, title, words, features in cases:
        ui(screen.chat, title)
        ui(screen.find, text=words, seconds=60)
        time.sleep(8)
        ui(screen.window).set_focus()
        ui(screen.click, text=words, seconds=15, button="right")
        def open_message_menu():
            items = visible_menu_items()
            return items if "Copy" in items else None

        choices = until(open_message_menu, timeout=12)
        expected = bool(features)
        assert any(choice.startswith("More reactions") for choice in choices) == expected
        assert not any(choice in {"React…", "Remove reaction"} for choice in choices)
        if not expected:
            assert not any(choice.startswith("React with ") for choice in choices)
        keyboard.send_keys("{ESC}")
        until(lambda: "Copy" not in visible_menu_items(), timeout=10)
        print(f"Reaction menu in {thread} linked chat: {expected}", flush=True)
finally:
    if "scope" in globals() and "running" in scope:
        scope["running"].close()
    subprocess.run([str(exe), "--quit"], timeout=60)
