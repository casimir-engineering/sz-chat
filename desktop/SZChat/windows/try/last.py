"""The installer as a person sees it, and the way out."""

import os
import pathlib
import subprocess
import sys
import time

from pywinauto import Desktop

from screen import shot

home = pathlib.Path(os.environ["LOCALAPPDATA"])
setup = subprocess.Popen([str(pathlib.Path(sys.argv[1]).resolve())])
for second in range(8):
    time.sleep(1)
    for w in Desktop(backend="uia").windows():
        if "Setup" in w.window_text():
            w.set_focus()
            shot("setup")
            print("installer says:", [c.element_info.name for c in w.descendants() if c.element_info.name][:12])
            break
subprocess.run(["taskkill", "/f", "/t", "/pid", str(setup.pid)], capture_output=True)
time.sleep(1)
print("uninstalled:", subprocess.run([str(home / "Programs" / "SZ Chat" / "unins000.exe"), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode)
time.sleep(15)
print("left:", [p.name for p in (home / "Programs" / "SZ Chat").glob("*")])
print("program left:", (home / "Programs" / "SZ Chat").exists(), "chats left:", (home / "SZChat" / "Friends" / "friends.sqlite").exists())
print(subprocess.run(["tasklist"], capture_output=True, text=True, errors="replace").stdout.count("SZ Chat.exe"), "still open")
