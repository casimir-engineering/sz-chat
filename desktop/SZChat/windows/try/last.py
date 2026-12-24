"""The installer as a person sees it, and the way out."""

import os
import pathlib
import subprocess
import sys
import time

from screen import shot

home = pathlib.Path(os.environ["LOCALAPPDATA"])
setup = subprocess.Popen([str(pathlib.Path(sys.argv[1]).resolve())])
time.sleep(5)
shot("setup")
subprocess.run(["taskkill", "/f", "/t", "/pid", str(setup.pid)], capture_output=True)
time.sleep(1)
print("uninstalled:", subprocess.run([str(home / "Programs" / "SZ Chat" / "unins000.exe"), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode)
time.sleep(4)
print("program left:", (home / "Programs" / "SZ Chat").exists(), "chats left:", (home / "SZChat" / "Friends" / "friends.sqlite").exists())
print(subprocess.run(["tasklist"], capture_output=True, text=True, errors="replace").stdout.count("SZ Chat.exe"), "still open")
