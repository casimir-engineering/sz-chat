"""Compare the archived and candidate AppImages inside the offline test container."""

import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import sqlite3
import subprocess
import sys


PIN_HASH = os.environ["SZCHAT_TRIAL_PIN_SHA"]
BASELINE_HASH = "dee2e057ede1019f929d2a822a9187d2f9ac9b9d8f265bc44b0db3082de7cd33"
SMOKE_HASH = "4b24a98cc29a4efb74fa7f384d1dbcbc665e810dbde69c8b629e1538f21b3338"
CORE_HASH = "a14c39db273c9fece36cadea66d729cca1273651935fbb87f45d6f87931014c8"
RENDERER_HASH = "4e27dab4f3fed65476ee2cdcf286713831f3dfcc7207db97504a6d1ff2f79964"


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def digest(path):
    with path.open("rb") as stream:
        result = hashlib.sha256()
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            result.update(block)
    return result.hexdigest()


def pins():
    path = Path("/trial-pins.json")
    require(digest(path) == PIN_HASH, "The reviewed trial pin changed.")
    value = json.loads(path.read_text())
    require(value["core_projection"] == CORE_HASH and value["chat_bubble_sha256"] == RENDERER_HASH,
            "Source pin mismatch.")
    require(isinstance(value["candidate_build"], int) and value["candidate_build"] > 99
            and isinstance(value["candidate_run"], int) and value["candidate_run"] > 0
            and value["candidate_run"] != 52472779670
            and re.fullmatch(r"[0-9a-f]{40}", value["candidate_commit"]), "Invalid candidate provenance.")
    for key in ("candidate_sha256", "fixture_sha256"):
        require(re.fullmatch(r"[0-9a-f]{64}", value[key]), "Invalid trial artifact pin.")
    return value


def baseline_smoke():
    path = Path("/smoke.py")
    require(digest(path) == SMOKE_HASH, "The verified baseline smoke source changed.")
    spec = importlib.util.spec_from_file_location("baseline_smoke", path)
    base = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(base)
    require(base.DIGEST == BASELINE_HASH, "The verified baseline package pin changed.")
    base.verify_environment()
    for name in ("/candidate.AppImage", "/cancel-fixture", "/trial-pins.json", "/upgrade.py"):
        require(os.statvfs(name).f_flag & os.ST_RDONLY, "Trial input is writable.")
    return base


def profile_env(root):
    env = {
        "HOME": str(root / "home"), "XDG_CONFIG_HOME": str(root / "config"),
        "XDG_CACHE_HOME": str(root / "cache"), "XDG_DATA_HOME": str(root / "data"),
        "XDG_STATE_HOME": str(root / "state"), "XDG_RUNTIME_DIR": str(root / "run"),
        "XDG_SESSION_TYPE": "x11", "QT_QPA_PLATFORM": "xcb", "QT_SCALE_FACTOR": "1",
        "DBUS_SYSTEM_BUS_ADDRESS": f"unix:path={root}/disabled-system-bus",
        "PULSE_SERVER": f"unix:{root}/disabled-audio", "PIPEWIRE_REMOTE": "disabled-pipewire",
    }
    for name in ("home", "config", "cache", "data", "state", "run"):
        (root / name).mkdir(mode=0o700)
    return env


def extract(source, directory, expected):
    directory.mkdir(mode=0o700)
    package = directory / "SZChat.AppImage"
    shutil.copyfile(source, package)
    require(digest(package) == expected, "AppImage digest mismatch.")
    package.chmod(0o500)
    subprocess.run([package, "--appimage-extract"], cwd=directory, check=True, timeout=65,
                   stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    appdir = directory / "squashfs-root"
    require((appdir / "AppRun").resolve(strict=True) == appdir / "usr/bin/szchat",
            "Unexpected AppRun target.")
    return appdir


def stored_identity(profile):
    # Compare only the public identifier in the disposable helper-created store.
    database = profile / "friends.sqlite"
    require(database.is_file() and not database.is_symlink()
            and database.resolve(strict=True) == database, "Disposable helper store is missing.")
    with sqlite3.connect(database.as_uri() + "?mode=ro", uri=True) as connection:
        value = connection.execute("SELECT value FROM meta WHERE key = 'identity_pk'").fetchone()
    require(value is not None and re.fullmatch(r"[0-9a-f]{64}", value[0]), "Disposable identity is missing.")
    return value[0]


def upgrade(base, pin):
    require(os.environ.get("XDG_RUNTIME_DIR") == str(base.ROOT / "run")
            and os.environ.get("DBUS_SESSION_BUS_ADDRESS", "").startswith("unix:")
            and os.environ.get("DISPLAY", "").startswith(":"), "Private display or session bus missing.")
    require(not base.PROFILE.exists(), "Expected a fresh disposable profile.")

    base.APPDIR = extract(Path("/archive.AppImage"), base.ROOT / "old", BASELINE_HASH)
    candidate = extract(Path("/candidate.AppImage"), base.ROOT / "candidate", pin["candidate_sha256"])
    print("Both pinned Linux AppImage digests verified.", flush=True)
    app = base.app_command()
    window, helper = base.ready(app)
    size = ("1130", "690") if base.window_size(window) != ("1130", "690") else ("1070", "650")
    base.xdotool("windowsize", "--sync", window, *size)
    require(base.window_size(window) == size, "Could not seed the baseline window size.")
    base.close(app, helper)
    identity = stored_identity(base.PROFILE)

    base.APPDIR = candidate
    for _ in range(2):
        app = base.app_command()
        window, helper = base.ready(app)
        require(base.window_size(window) == size, "Candidate did not restore saved geometry.")
        base.close(app, helper)
        require(stored_identity(base.PROFILE) == identity, "Candidate changed the disposable identity.")
    print("Candidate started, connected to its helper, and retained build 99 geometry and identity.", flush=True)

    fixture = candidate / "usr/bin/SZChatLinuxCancelTrial"
    shutil.copyfile("/cancel-fixture", fixture)
    require(digest(fixture) == pin["fixture_sha256"], "Cancel fixture digest mismatch.")
    fixture.chmod(0o500)
    root = base.ROOT / "cancel"
    root.mkdir(mode=0o700)
    env = dict(os.environ, **profile_env(root))
    env.update(SZCHAT_LINUX_QT_FIXTURE=str(root), QT_PLUGIN_PATH=str(candidate / "usr/plugins"),
               LD_LIBRARY_PATH=str(candidate / "usr/lib"))
    result = subprocess.run([fixture], env=env, cwd=root, timeout=35, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    milestone = "Linux Qt Cancel center, corner, RTL and keyboard passed."
    require(result.returncode == 0 and result.stdout.strip() == milestone, "Linux Qt Cancel fixture failed.")
    print(milestone, flush=True)


def main():
    base = baseline_smoke()
    pin = pins()
    if sys.argv[1:] == ["--session"]:
        upgrade(base, pin)
        return
    require(len(sys.argv) == 1, "Unexpected trial arguments.")
    os.umask(0o077)
    base.ROOT.mkdir(mode=0o700)
    os.environ.update(profile_env(base.ROOT))
    os.chdir(base.ROOT)
    os.execvp("dbus-run-session", [
        "dbus-run-session", "--", "xvfb-run", "-a", "-e", str(base.ROOT / "xvfb.log"),
        "-s", "-screen 0 1360x860x24 -nolisten tcp",
        sys.executable, "-IB", "/upgrade.py", "--session",
    ])


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, sqlite3.Error, subprocess.SubprocessError) as error:
        raise SystemExit(f"Linux parity trial failed ({type(error).__name__}).") from None
