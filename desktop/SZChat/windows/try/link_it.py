"""The first page while there is nothing yet, and the way from there to the profile of another device.

link_it.py <new installer> <helper> <folder>"""

import os
import pathlib
import subprocess
import sys
import time

import screen
from screen import click, find, parts, shot

new = pathlib.Path(sys.argv[1]).resolve()
subprocess.run([str(new), "/VERYSILENT", "/SUPPRESSMSGBOXES"])
home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat"
subprocess.Popen([str(home / "SZ Chat.exe")], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
screen.window(60)
time.sleep(12)
bad = []


def names():
    return [p.element_info.name for w in screen.windows() for p in [w, *w.descendants()] if p.element_info.name]


def must(what, good):
    print("RESULT", what, good, flush=True)
    if not good:
        bad.append(what)


now = names()
print("RESULT first page:", now, flush=True)
shot("first-page")
must("question and button:", "Already use SZ Chat on another device?" in now and "Link it" in now and "Add friends" in now)
click("useExisting")
time.sleep(2)
now = names()
print("RESULT after the click:", now[-12:], flush=True)
shot("after-link-it")
if any("Delete and Continue" in n for n in now):
    [p for w in screen.windows() for p in w.descendants(control_type="Button") if p.element_info.name == "Delete and Continue"][-1].click_input()
    find("joinField", seconds=60)
    time.sleep(1)
    now = names()
    shot("linking-page")
must("linking page:", any(n.startswith("Enter the Friends ID from your other device.") for n in now))
click("closeJoin")
time.sleep(1)
click("useExisting")
time.sleep(2)
must("and again from the first page:", any(n.startswith("Enter the Friends ID from your other device.") or "Delete and Continue" in n for n in names()))
from pywinauto import keyboard
keyboard.send_keys("{ESC}")
time.sleep(1)
screen.press("menu")
time.sleep(1)
click("menuDevices")
time.sleep(3)
now = names()
shot("devices")
print("RESULT devices:", [n for n in now if "device" in n.lower()], flush=True)
must("where Devices is:", any("On phones and tablets it is in Settings." in n for n in now))
must("its button keeps its name:", any(n.startswith("Use my existing profile") for n in now))
print("RESULT", "all steps done" if not bad else "FAILED: " + " ".join(bad), flush=True)
os._exit(1 if bad else 0)
