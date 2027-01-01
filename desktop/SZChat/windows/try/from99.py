"""On a clean Windows runner, update a disposable profile and sync it with a second test device."""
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
from peer import Peer

new, helper, work = [Path(arg).resolve() for arg in sys.argv[1:4]]
profile = Path(os.environ["LOCALAPPDATA"]) / "SZChat" / "Friends" / "friends.sqlite"
exe = Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat" / "SZ Chat.exe"
assert os.getenv("GITHUB_ACTIONS") == "true" and not profile.exists() and not exe.exists()
old = Path("99.exe").resolve()
urllib.request.urlretrieve("https://github.com/casimir-engineering/sz-chat/releases/download/v0.5.0-preview.304/SZChat-windows-x64.exe", old)
assert hashlib.sha256(old.read_bytes()).hexdigest() == "a72492bbcf10f6308283bbb3393b54289c303287dcab7b0eb00be4b276265562"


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
screen.click("closeAdd")
setup = subprocess.Popen([str(new), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/UPDATE=1"])
subprocess.run([str(exe), "--quit"], timeout=60)
assert setup.wait(timeout=300) == 0
assert helper.read_bytes() == (exe.parent / "szchat-helper.exe").read_bytes()
screen.window(60)
assert until(identify) == original
print("Existing profile retained after upgrade", flush=True)
peer = Peer(helper, work, "second")
with open(os.devnull, "w") as silent, contextlib.redirect_stdout(silent):
    joining = peer.sub("join")
    peer.ask("join_profile", friends_id=original)
    screen.click("joinRequest", seconds=90)
    screen.click("approve_join", seconds=45)
    digits = "".join(c for c in screen.find("joinCode", seconds=30).element_info.name if c.isdigit())
    peer.wait(joining, lambda data: (data.get("code_field") or {}).get("enabled"), 60)
    peer.ask("enter_join_code", code=digits)
    peer.wait(joining, lambda data: data.get("state") == "joined", 60)
    peer.ask("set_name", name="Second profile")
    until(lambda: read("SELECT name FROM profile WHERE id=1") == "Second profile")
print("Profile changes synchronized", flush=True)
until(lambda: read("SELECT count(*) FROM sqlite_master WHERE type='index' AND name='sync_events_lamport'"))
print("Clock index ready", flush=True)
peer.stop()
subprocess.run([str(exe), "--quit"], timeout=60)
