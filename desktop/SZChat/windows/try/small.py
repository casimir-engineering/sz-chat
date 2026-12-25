"""Updates with only what changed: the installed files against those of the build, one such update, and one after an
installed file was changed, which has to take the whole package.

small.py <trial>"""

import os
import pathlib
import shutil
import subprocess
import sys
import time

import win32api
from pywinauto import keyboard

import screen
from screen import click, find, shot

NAME = "SZChat-windows-x64"
trial = pathlib.Path(sys.argv[1]).resolve()
old, new = sorted(p.name for p in trial.iterdir() if p.name.isdigit())
home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat"
root = pathlib.Path(__file__).resolve().parents[4]
failed = []


def say(*words):
    print("RESULT", *words, flush=True)


def version():
    return win32api.GetFileVersionInfo(str(home / "SZ Chat.exe"), "\\")["FileVersionLS"] & 65535


def leave():
    subprocess.run([str(home / "SZ Chat.exe"), "--quit"], timeout=30)
    time.sleep(4)


def install():
    code = subprocess.run([str(trial / old / f"{NAME}.exe"), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode
    time.sleep(3)
    leave()
    return code


def update(name):
    """From the start to the new version. What was asked for stands in the feed's own list."""
    for kept in pathlib.Path(os.environ["LOCALAPPDATA"]).rglob("updates"):
        if kept.is_dir() and kept != home:
            shutil.rmtree(kept, ignore_errors=True)
    listed = pathlib.Path("shots") / f"feed-{name}.txt"
    feed = subprocess.Popen([sys.executable, str(root / "desktop/SZChat/windows/trial.py"), "serve", str(trial)], stdout=subprocess.DEVNULL, stderr=open(listed, "w"))
    time.sleep(1)
    subprocess.Popen([str(home / "SZ Chat.exe")])
    screen.window()
    time.sleep(2)
    click("menu")
    begin, seen = time.monotonic(), []
    while time.monotonic() - begin < 90:
        now = find("appUpdate").element_info.name
        if not seen or seen[-1] != now:
            seen.append(now)
        if now.startswith(("Check for", "Up to date")):
            click("appUpdate")
        if "Restart" in now or "Retry" in now:
            break
        time.sleep(0.2)
    say(name, "button:", seen[:3] + seen[-2:], round(time.monotonic() - begin, 1), "s")
    kept = [(f.name[-20:], f.stat().st_size) for d in pathlib.Path(os.environ["LOCALAPPDATA"]).rglob("updates") if d.is_dir() for f in d.iterdir() if f.is_file()]
    say(name, "kept:", kept)
    click("appUpdate")
    time.sleep(1)
    [w for w in screen.window().descendants(control_type="Button") if w.element_info.name == "Restart"][-1].click_input()
    begin = time.monotonic()
    time.sleep(3)
    while time.monotonic() - begin < 60:
        try:
            if version() == int(new) and screen.windows():
                break
        except Exception:
            pass
        time.sleep(0.5)
    say(name, "now", version(), "window back:", bool(screen.windows()), round(time.monotonic() - begin, 1), "s")
    time.sleep(4)
    shot(name)
    feed.kill()
    feed.wait()
    asked = [line.split('"')[1].split()[1] + " " + line.split()[-2] for line in listed.read_text().splitlines() if '"GET' in line]
    say(name, "asked for:", sorted(set(asked)))
    if version() != int(new):
        failed.append(name)
    leave()
    return any(".zst" in a for a in asked), any(a.startswith(f"/{NAME}.exe") for a in asked)


say("installed", install(), "version", version())
copy = pathlib.Path("installed")
shutil.copytree(home, copy, ignore=shutil.ignore_patterns("unins000.*"))
subprocess.run([sys.executable, "-B", str(root / "updates/deltas.py"), str(copy), "installed.tree"], check=True)
same = pathlib.Path("installed.tree").read_bytes() == (trial / old / f"{NAME}.tree").read_bytes()
say("the installed files are those of the build, byte for byte:", same)
if not same:
    failed.append("tree")
    there = lambda d: {str(p.relative_to(d)): p.stat().st_size for p in d.rglob("*") if p.is_file()}
    say("installed:", there(copy))
say("sizes:", {p.name: p.stat().st_size for d in (trial, trial / new) for p in d.iterdir() if p.is_file()})
small, whole = update("small")
if not small or whole:
    failed.append("small update took the whole package")
# The installer refuses to go back to an earlier version, so the later one goes first.
subprocess.run([str(home / "unins000.exe"), "/VERYSILENT", "/SUPPRESSMSGBOXES"])
time.sleep(5)
say("installed again", install(), "version", version())
with open(home / "LICENSE", "ab") as file:
    file.write(b"\n")
small, whole = update("changed")
if not whole:
    failed.append("changed file, but no whole package")
say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
