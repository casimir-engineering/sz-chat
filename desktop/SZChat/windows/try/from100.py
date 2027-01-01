"""On a clean Windows runner, update a disposable profile and paste a picture into feedback without sending it."""
import contextlib
import hashlib
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import time
import urllib.request

import screen
from io import BytesIO
from PIL import Image
from pywinauto import keyboard
import win32clipboard

new, helper, work = [Path(arg).resolve() for arg in sys.argv[1:4]]
profile = Path(os.environ["LOCALAPPDATA"]) / "SZChat" / "Friends" / "friends.sqlite"
exe = Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat" / "SZ Chat.exe"
assert os.getenv("GITHUB_ACTIONS") == "true" and not profile.exists() and not exe.exists()
old = Path("100.exe").resolve()
urllib.request.urlretrieve("https://github.com/casimir-engineering/sz-chat/releases/download/v0.5.0-preview.308/SZChat-windows-x64.exe", old)
assert hashlib.sha256(old.read_bytes()).hexdigest() == "014fdf805a739aa92f5a9953dec82a162ba8e259c2407aba80071eff4d72b863"


def until(check, timeout=60):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if result := check():
            return result
        time.sleep(0.3)
    raise TimeoutError("the profile did not update")


def read(sql):
    try:
        with contextlib.closing(sqlite3.connect(profile.as_uri() + "?mode=ro", uri=True)) as db:
            row = db.execute(sql).fetchone()
            return row and row[0]
    except sqlite3.OperationalError:
        return None


def identify():
    return read("SELECT friends_id FROM profile WHERE friends_id_state > 0")


def launch():
    subprocess.Popen([str(exe)], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    screen.window(60)


subprocess.run([str(old), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"], check=True)
launch()
screen.click("addFriends", seconds=60)
original = until(identify, 90)
setup = subprocess.Popen([str(new), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/UPDATE=1"])
subprocess.run([str(exe), "--quit"], timeout=60)
assert setup.wait(timeout=300) == 0
assert helper.read_bytes() == (exe.parent / "szchat-helper.exe").read_bytes()
screen.window(60)
assert until(identify) == original
print("Existing profile retained after upgrade", flush=True)
with open(os.devnull, "w") as silent, contextlib.redirect_stdout(silent):
    screen.click("feedback", seconds=45)
    screen.click("feedbackText")
    made = BytesIO()
    Image.new("RGB", (480, 240), (16, 170, 77)).save(made, "BMP")
    win32clipboard.OpenClipboard()
    try:
        win32clipboard.EmptyClipboard()
        win32clipboard.SetClipboardData(win32clipboard.CF_DIB, made.getvalue()[14:])
    finally:
        win32clipboard.CloseClipboard()
    keyboard.send_keys("^v")
    screen.find("feedbackRestore")
    assert not screen.seen("feedbackHide")
    screen.click("feedbackRestore")
    screen.find("feedbackHide")
    assert not screen.seen("feedbackRestore")
    screen.click("cancelFeedback")
print("Pasted picture preview appeared and the original screenshot was restored", flush=True)
subprocess.run([str(exe), "--quit"], timeout=60)
