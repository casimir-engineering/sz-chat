"""Drive the real updater in the existing disposable Linux desktop runner."""

import hashlib
import os
from pathlib import Path
import pwd
import shutil
import socket
import subprocess
import sys
import time

import smoke

HOME = Path("/home/sz-updater")
APP = HOME / "SZChat.AppImage"
TEMP = HOME / "tmp"
FEED = Path("/feed/appimage-trial/SZChat-linux-x64.AppImage")
START = Path("/start.AppImage")


def digest(image):
    result = hashlib.sha256()
    with image.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            result.update(block)
    return result.hexdigest()


def wait_for(probe, seconds, message):
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        if result := probe():
            return result
        time.sleep(0.15)
    raise SystemExit(message)


def app_window(wanted_dir=None, excluded_pids=()):
    for window in smoke.xdotool("search", "--onlyvisible", "--name", "^SZ Chat$").splitlines():
        pid = smoke.xdotool("getwindowpid", window)
        if not pid.isdecimal() or pid in excluded_pids:
            continue
        try:
            executable = Path(f"/proc/{pid}/exe").readlink()
            appdir = executable.parent.parent.parent
            if (appdir.parent != TEMP or not appdir.name.startswith("appimage_extracted_")
                    or executable != appdir / "usr/bin/szchat"
                    or (wanted_dir is not None and appdir != wanted_dir)):
                continue
            smoke.APPDIR = appdir
            if helper := smoke.connected_helper(int(pid)):
                return pid, appdir, helper
        except (FileNotFoundError, ProcessLookupError):
            continue
    return None


def click(screen, *, control=None, title=None, seconds=20):
    def matches():
        shown = [part for part in screen.parts() if part.on and "button" in part.role
                 and (control is None or part.id == control)
                 and (title is None or part.name == title)]
        smoke.require(len(shown) <= 1, "Updater control was ambiguous.")
        return shown[0] if shown else None

    x, y, width, height = wait_for(matches, seconds, "Updater control was not visible.").box
    smoke.require(screen.run("xdotool", "mousemove", str(x + width // 2), str(y + height // 2),
                             "click", "1", timeout=3).returncode == 0, "X11 click failed.")
    time.sleep(0.5)


def approve():
    import screen

    click(screen, control="menu")
    click(screen, control="menuProfile")
    click(screen, control="appUpdate", title="Restart to update", seconds=100)
    wait_for(lambda: any("Restart SZ Chat to install build 100?" in part.name for part in screen.parts()),
             10, "The build 100 confirmation was not visible.")
    click(screen, title="Restart", seconds=10)


def run(mode, start_hash, offered_hash):
    smoke.require(digest(START) == start_hash and digest(FEED) == offered_hash and start_hash != offered_hash,
                  "AppImage hashes did not match the prepared inputs.")
    shutil.copyfile(START, APP)
    APP.chmod(0o700)
    initial_inode = APP.stat().st_ino
    smoke.HELPER_SOCKET = HOME / "data/SZChat/Friends/ipc/helper.sock"
    with subprocess.Popen([sys.executable, "-EsB", "/github_emulator.py", "--root", "/feed", "--port", "8471"],
                          stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as feed:
        try:
            def listening():
                if feed.poll() is not None:
                    raise SystemExit("Loopback feed exited early.")
                try:
                    with socket.create_connection(("127.0.0.1", 8471), timeout=0.2):
                        return True
                except OSError:
                    return False

            wait_for(listening, 5, "Loopback feed did not start.")
            print("Linux updater runtime: loopback feed ready.", flush=True)
            initial = subprocess.Popen([APP], stdin=subprocess.DEVNULL,
                                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            original, old_dir, _ = wait_for(app_window, 35, "Starter window and helper did not become ready.")
            print("Linux updater runtime: starter ready.", flush=True)
            approve()
            print("Linux updater runtime: restart clicked.", flush=True)
            candidate, new_dir, helper = wait_for(lambda: app_window(excluded_pids=(original,)), 60,
                                                  "Replacement window and helper did not become ready.")
            candidate_inode = APP.stat().st_ino
            smoke.require(new_dir != old_dir and candidate_inode != initial_inode and digest(APP) == offered_hash,
                          "Candidate did not run at the installed AppImage path.")
            print("Linux updater runtime: candidate ready.", flush=True)
            smoke.require(initial.wait(timeout=12) == 0, "The original AppImage did not close cleanly.")
            expected = (candidate, new_dir, helper)
            expected_inode, expected_hash = candidate_inode, offered_hash
            if mode == "recovery":
                expected = wait_for(lambda: app_window(excluded_pids=(original, candidate)), 42,
                                    "The restored window and helper did not become ready.")
                expected_inode, expected_hash = initial_inode, start_hash
            wait_for(lambda: not tuple(HOME.glob(".szchat-update-*")), 10, "Update staging was not cleared.")
            smoke.require(APP.stat().st_ino == expected_inode and digest(APP) == expected_hash
                          and app_window(expected[1]) == expected, "Installed AppImage or live process did not match the outcome.")
            if mode == "recovery":
                smoke.require(not Path(f"/proc/{candidate}/exe").is_symlink() and not (helper / "exe").is_symlink(),
                              "The rolled-back candidate or its helper is still running.")
        finally:
            feed.terminate()
            feed.wait(timeout=5)
    print(f"Linux offline AppImage {mode} passed.", flush=True)


def main():
    mode, start_hash, offered_hash = sys.argv[1:4]
    smoke.require(mode in ("replacement", "recovery"), "Unknown isolated updater case.")
    smoke.ARCHIVE = START
    smoke.verify_environment()
    smoke.require(Path(pwd.getpwuid(os.geteuid()).pw_dir) == HOME == HOME.resolve()
                  and HOME.stat().st_uid == os.geteuid() and (HOME.stat().st_mode & 0o777) == 0o700
                  and os.statvfs(FEED).f_flag & os.ST_RDONLY, "Disposable home or feed mount is invalid.")
    if sys.argv[4:] == ["--session"]:
        print("Linux updater runtime: desktop session entered.", flush=True)
        return run(mode, start_hash, offered_hash)
    smoke.require(len(sys.argv) == 4 and not any(HOME.iterdir()), "Disposable updater home is not empty.")
    print("Linux updater runtime: container admitted.", flush=True)
    os.umask(0o077)
    for directory in ("config", "cache", "data", "state", "run", "tmp"):
        (HOME / directory).mkdir(mode=0o700)
    os.environ.update(HOME=str(HOME), TMPDIR=str(TEMP), APPIMAGE_EXTRACT_AND_RUN="1",
                      QT_ACCESSIBILITY="1", QT_LINUX_ACCESSIBILITY_ALWAYS_ON="1", QT_QPA_PLATFORM="xcb",
                      XDG_SESSION_TYPE="x11", DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={HOME}/no-system-bus",
                      PULSE_SERVER=f"unix:{HOME}/no-audio", PIPEWIRE_REMOTE=str(HOME / "no-pipewire"),
                      SHOTS=str(HOME / "unused"), **{f"XDG_{name}_HOME": str(HOME / name.lower())
                                                 for name in ("CONFIG", "CACHE", "DATA", "STATE")})
    os.environ["XDG_RUNTIME_DIR"] = str(HOME / "run")
    os.chdir(HOME)
    os.execvp("dbus-run-session", ["dbus-run-session", "--", "xvfb-run", "-a", "-e", "/dev/null",
                                  "-s", "-screen 0 1360x860x24 -nolisten tcp",
                                  sys.executable, "-EsB", "/updater.py", *sys.argv[1:], "--session"])


if __name__ == "__main__":
    main()
