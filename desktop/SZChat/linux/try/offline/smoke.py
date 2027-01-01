"""Run the archived desktop only inside the private container from launch.sh."""

import hashlib
import os
from pathlib import Path
import platform
import shutil
import socket
import subprocess
import sys
import time


ARCHIVE = Path("/archive.AppImage")
DIGEST = "dee2e057ede1019f929d2a822a9187d2f9ac9b9d8f265bc44b0db3082de7cd33"
ROOT = Path("/tmp/sz-smoke")
PRIVATE_ARCHIVE = ROOT / "SZChat-linux-x64.AppImage"
APPDIR = ROOT / "squashfs-root"
PROFILE = ROOT / "data/SZChat/Friends"
HELPER_SOCKET = PROFILE / "ipc/helper.sock"


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def verify_environment():
    require(Path("/.dockerenv").is_file() and os.geteuid() == 1000,
            "Requires the non-root disposable Docker container.")
    require(sys.platform == "linux" and platform.machine() == "x86_64",
            "Requires Linux amd64.")
    os_release = Path("/etc/os-release").read_text().splitlines()
    require("ID=ubuntu" in os_release and 'VERSION_ID="22.04"' in os_release,
            "Requires Ubuntu 22.04.")
    require({name for _, name in socket.if_nameindex()} == {"lo"},
            "Expected only a loopback interface.")
    require(all(os.statvfs(path).f_flag & os.ST_RDONLY for path in ("/", ARCHIVE, "/smoke.py")),
            "Expected read-only system, package and launcher mounts.")
    require(not any(Path("/dev").glob("video*")) and not Path("/dev/snd").exists(),
            "Real video or audio devices are present.")


def bootstrap():
    for name in ("dbus-run-session", "Xvfb", "xauth", "xvfb-run", "xdotool"):
        require(shutil.which(name), f"Container is missing {name}.")

    os.umask(0o077)
    ROOT.mkdir()
    digest = hashlib.sha256()
    with ARCHIVE.open("rb") as package, PRIVATE_ARCHIVE.open("xb") as copied:
        for block in iter(lambda: package.read(1024 * 1024), b""):
            copied.write(block)
            digest.update(block)
    require(digest.hexdigest() == DIGEST, "Archived package hash mismatch.")
    PRIVATE_ARCHIVE.chmod(0o500)
    print("Archived Linux build 99 package hash verified.", flush=True)

    for name in ("home", "config", "cache", "data", "state", "run"):
        (ROOT / name).mkdir()
    os.environ.update(
        HOME=str(ROOT / "home"),
        XDG_CONFIG_HOME=str(ROOT / "config"),
        XDG_CACHE_HOME=str(ROOT / "cache"),
        XDG_DATA_HOME=str(ROOT / "data"),
        XDG_STATE_HOME=str(ROOT / "state"),
        XDG_RUNTIME_DIR=str(ROOT / "run"),
        XDG_SESSION_TYPE="x11",
        QT_QPA_PLATFORM="xcb",
        QT_SCALE_FACTOR="1",
        DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={ROOT}/disabled-system-bus",
        PULSE_SERVER=f"unix:{ROOT}/disabled-audio",
        PIPEWIRE_REMOTE=str(ROOT / "disabled-pipewire"),
    )
    os.chdir(ROOT)
    os.execvp("dbus-run-session", [
        "dbus-run-session", "--", "xvfb-run", "-a", "-e", str(ROOT / "xvfb.log"),
        "-s", "-screen 0 1360x860x24 -nolisten tcp",
        sys.executable, "-IB", "/smoke.py", "--session",
    ])


def xdotool(*args):
    result = subprocess.run(["xdotool", *args], text=True,
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=3)
    return result.stdout.strip() if result.returncode == 0 else ""


def window_size(window):
    lines = xdotool("getwindowgeometry", "--shell", window).splitlines()
    values = dict(line.split("=", 1) for line in lines if "=" in line)
    return values.get("WIDTH"), values.get("HEIGHT")


def connected_helper(app_pid):
    """Find the bundled child holding the connected private helper socket."""
    inodes = set()
    for line in Path("/proc/net/unix").read_text().splitlines()[1:]:
        fields = line.split(maxsplit=7)
        if len(fields) == 8 and fields[5] == "03" and fields[7] == str(HELPER_SOCKET):
            inodes.add(f"socket:[{fields[6]}]")
    if not inodes:
        return None
    children = Path(f"/proc/{app_pid}/task/{app_pid}/children").read_text().split()
    executable = APPDIR / "usr/bin/szchat-helper"
    for child in children:
        proc = Path("/proc") / child
        try:
            if (proc / "exe").readlink() != executable:
                continue
            for fd in (proc / "fd").iterdir():
                try:
                    if str(fd.readlink()) in inodes:
                        return proc
                except FileNotFoundError:
                    continue
        except FileNotFoundError:
            continue
    return None


def ready(app):
    until = time.monotonic() + 20
    while time.monotonic() < until:
        require(app.poll() is None, f"Extracted app exited before becoming ready ({app.returncode}).")
        matches = xdotool("search", "--onlyvisible", "--all", "--pid", str(app.pid),
                          "--name", "^SZ Chat$").splitlines()
        helper = connected_helper(app.pid)
        if matches and helper:
            require(len(matches) == 1, "More than one visible main window for the launch PID.")
            return matches[0], helper
        time.sleep(0.2)
    raise SystemExit("Timed out waiting for the visible main window and connected bundled helper.")


def app_command(*args):
    return subprocess.Popen([APPDIR / "AppRun", *args], stdin=subprocess.DEVNULL,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def close(app, helper):
    quit_request = app_command("--quit")
    require(quit_request.wait(timeout=8) == 0, "The desktop quit request failed.")
    require(app.wait(timeout=12) == 0, "The desktop did not exit cleanly.")
    until = time.monotonic() + 5
    while (helper / "exe").is_symlink() and time.monotonic() < until:
        time.sleep(0.2)
    require(not (helper / "exe").is_symlink(), "The bundled helper remained after desktop exit.")


def smoke():
    require(os.environ.get("XDG_RUNTIME_DIR") == str(ROOT / "run")
            and os.environ.get("DBUS_SESSION_BUS_ADDRESS", "").startswith("unix:")
            and os.environ.get("DISPLAY", "").startswith(":"),
            "Expected the private X11 and D-Bus session.")
    subprocess.run([PRIVATE_ARCHIVE, "--appimage-extract"], cwd=ROOT, check=True, timeout=70,
                   stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    require((APPDIR / "AppRun").resolve(strict=True) == APPDIR / "usr/bin/szchat",
            "Extracted AppRun has an unexpected target.")
    require(not PROFILE.exists(), "The first launch requires an empty profile.")

    app = app_command()
    window, helper = ready(app)
    print("Extracted app window and bundled helper IPC are up.", flush=True)
    target = ("1130", "690") if window_size(window) != ("1130", "690") else ("1070", "650")
    xdotool("windowsize", "--sync", window, *target)
    require(window_size(window) == target, "The window did not accept the test size.")
    close(app, helper)

    app = app_command()
    window, helper = ready(app)
    require(window_size(window) == target, "The saved window size did not survive restart.")
    close(app, helper)
    print("Restart restored the saved window size. Both runs exited with their helpers.", flush=True)


if __name__ == "__main__":
    verify_environment()
    try:
        if sys.argv[1:] == ["--session"]:
            smoke()
        else:
            bootstrap()
    except (OSError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Smoke check could not complete ({type(error).__name__}).") from error
