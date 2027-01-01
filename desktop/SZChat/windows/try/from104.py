"""Verify startup and a disposable profile through the Windows 104 to 105 installer upgrade."""

import argparse
import contextlib
import hashlib
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import time
import winreg

OLD_SHA256 = "f985b9c955bd166bf57fb731e05a4af6c9abb556f00aa57b87be7934113c4bbf"
SETUP_FLAGS = ("/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART")


def until(check, timeout=60):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if value := check():
            return value
        time.sleep(0.25)
    raise TimeoutError("Expected startup state did not arrive")


def sha256(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def private_ui(action, *args, **kwargs):
    with open(os.devnull, "w") as silent, contextlib.redirect_stdout(silent):
        return action(*args, **kwargs)


def quiet_preferences():
    app_key = r"Software\Shenzhen\SZ Chat"
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, app_key):
            raise RuntimeError("Existing SZ Chat app preferences")
    except FileNotFoundError:
        pass
    with winreg.CreateKey(winreg.HKEY_CURRENT_USER, app_key + r"\alerts") as alerts:
        for setting in ("enabled", "sound", "calls"):
            winreg.SetValueEx(alerts, setting, 0, winreg.REG_SZ, "false")


def read_identity(profile):
    try:
        with contextlib.closing(sqlite3.connect(profile.as_uri() + "?mode=ro", uri=True, timeout=1)) as db:
            row = db.execute("SELECT friends_id FROM profile WHERE friends_id_state > 0").fetchone()
            return row and row[0]
    except sqlite3.OperationalError:
        return None


def powershell(command, **variables):
    return subprocess.run(
        ["powershell", "-NoProfile", "-NonInteractive", "-Command", command],
        env=dict(os.environ, **variables), check=True, capture_output=True, text=True, timeout=15,
    ).stdout.strip()


def installed_build(exe):
    return int(powershell("(Get-Item -LiteralPath $env:SZCHAT_TRIAL_EXE).VersionInfo.FilePrivatePart",
                          SZCHAT_TRIAL_EXE=str(exe)))


def verify_window(screen, exe):
    window = private_ui(screen.window, 60)
    assert window.is_visible()
    pid = window.element_info.process_id
    image = powershell("(Get-Process -Id ([int]$env:SZCHAT_TRIAL_PID) -ErrorAction Stop).Path",
                       SZCHAT_TRIAL_PID=str(pid))
    assert image and Path(image).samefile(exe)
    return pid


def trial(args, stage):
    assert os.name == "nt" and os.getenv("GITHUB_ACTIONS") == "true"
    assert sys.version_info >= (3, 11) and __debug__
    root = Path(os.environ["LOCALAPPDATA"])
    state = root / "SZChat"
    profile = state / "Friends" / "friends.sqlite"
    exe = root / "Programs" / "SZ Chat" / "SZ Chat.exe"
    assert not state.exists() and not exe.parent.exists() and not args.work.exists()
    assert not os.getenv("SZFRIENDS_STATE_DIR")
    assert sha256(args.old) == OLD_SHA256
    assert sha256(args.new) == args.candidate_sha256
    assert args.helper.is_file()

    quiet_preferences()
    args.work.mkdir()
    os.chdir(args.work)
    import screen

    setup = None
    old_app = None
    try:
        stage[0] = "P02"
        subprocess.run([str(args.old), *SETUP_FLAGS], check=True, timeout=300)
        assert installed_build(exe) == 104

        stage[0] = "P03"
        old_app = subprocess.Popen([str(exe)], stdin=subprocess.DEVNULL,
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        assert verify_window(screen, exe) == old_app.pid
        private_ui(screen.click, "addFriends", seconds=60)
        original = until(lambda: read_identity(profile), timeout=90)

        stage[0] = "P04"
        setup = subprocess.Popen([str(args.new), *SETUP_FLAGS, "/UPDATE=1"])
        subprocess.run([str(exe), "--quit"], check=True, timeout=60)
        assert setup.wait(timeout=300) == 0
        old_app.wait(timeout=20)

        stage[0] = "P05"
        assert installed_build(exe) == 105
        assert sha256(args.helper) == sha256(exe.parent / "szchat-helper.exe")

        stage[0] = "P06"
        verify_window(screen, exe)
        private_ui(screen.find, "addFriends", seconds=30)
        assert until(lambda: read_identity(profile)) == original
    finally:
        if setup is not None and setup.poll() is None:
            with contextlib.suppress(OSError, subprocess.TimeoutExpired):
                setup.terminate()
                setup.wait(timeout=15)
        if old_app is not None and exe.is_file():
            with contextlib.suppress(OSError, subprocess.TimeoutExpired):
                subprocess.run([str(exe), "--quit"], timeout=60)


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    for name in ("old", "new", "helper", "work"):
        parser.add_argument(name, type=lambda value: Path(value).resolve())
    parser.add_argument("--candidate-sha256", required=True)
    parser.add_argument("--failure-code", required=True, type=lambda value: Path(value).resolve())
    args = parser.parse_args()
    stage = ["P01"]
    try:
        trial(args, stage)
    except Exception:
        args.failure_code.write_text(stage[0], encoding="ascii")
        raise


if __name__ == "__main__":
    main()
