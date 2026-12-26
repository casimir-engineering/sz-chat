"""The published app updates itself with only what changed, from the real addresses.

real_small.py <published earlier installer> <published later installer> <the later one's .tree>"""

import os
import pathlib
import subprocess
import sys
import time

import psutil
import win32api

import screen
from screen import click, find, shot

old, new, tree = (pathlib.Path(a).resolve() for a in sys.argv[1:4])
home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat"
root = pathlib.Path(__file__).resolve().parents[4]


def say(*words):
    print("RESULT", *words, flush=True)


def version(file):
    return win32api.GetFileVersionInfo(str(file), "\\")["FileVersionLS"] & 65535


def names():
    """Which release places Windows has looked up."""
    out = subprocess.run(["powershell", "-NoProfile", "-Command", "Get-DnsClientCache | % Entry"], capture_output=True, text=True).stdout.split()
    return sorted({n for n in out if any(p in n for p in ("github", "sz-chat", "friends"))})


say("sizes:", old.stat().st_size, new.stat().st_size)
say("installed", subprocess.run([str(old), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode, "version", version(home / "SZ Chat.exe"))
time.sleep(3)
subprocess.run([str(home / "SZ Chat.exe"), "--quit"], timeout=30)
time.sleep(4)
subprocess.run(["ipconfig", "/flushdns"], stdout=subprocess.DEVNULL)
before = psutil.net_io_counters().bytes_recv
time.sleep(10)
idle = psutil.net_io_counters().bytes_recv - before
subprocess.Popen([str(home / "SZ Chat.exe")])
screen.window()
time.sleep(2)
click("menu")
begin, start, seen = time.monotonic(), psutil.net_io_counters().bytes_recv, []
while time.monotonic() - begin < 180:
    now = find("appUpdate").element_info.name
    if not seen or seen[-1] != now:
        seen.append(now)
    if now.startswith(("Check for", "Up to date")):
        click("appUpdate")
    if "Restart" in now or "Retry" in now:
        break
    time.sleep(0.1)
say("the button said:", seen, round(time.monotonic() - begin, 1), "s after the menu opened")
say("this machine received", psutil.net_io_counters().bytes_recv - before, "bytes since before the start; with nothing going on", idle, "in 10 s")
say("kept:", [(f.name, f.stat().st_size) for d in pathlib.Path(os.environ["LOCALAPPDATA"]).rglob("updates") if d.is_dir() for f in d.iterdir() if f.is_file()])
say("looked up:", names())
shot("ready")
click("appUpdate")
time.sleep(1)
[w for w in screen.window().descendants(control_type="Button") if w.element_info.name == "Restart"][-1].click_input()
begin = time.monotonic()
time.sleep(3)
while time.monotonic() - begin < 60:
    try:
        if version(home / "SZ Chat.exe") == version(new) and screen.windows():
            break
    except Exception:
        pass
    time.sleep(0.5)
say("now", version(home / "SZ Chat.exe"), "window back:", bool(screen.windows()), round(time.monotonic() - begin, 1), "s after the restart")
time.sleep(4)
shot("after")
subprocess.run([str(home / "SZ Chat.exe"), "--quit"], timeout=30)
time.sleep(4)
copy = pathlib.Path("installed")
import shutil
shutil.copytree(home, copy, ignore=shutil.ignore_patterns("unins000.*"))
subprocess.run([sys.executable, "-B", str(root / "updates/deltas.py"), str(copy), "installed.tree"], check=True)
say("the installed files are those of the published one, byte for byte:", pathlib.Path("installed.tree").read_bytes() == tree.read_bytes())
os._exit(0)
