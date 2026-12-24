"""How the installed helper ends when the app quits while a friend is connected.

ends.py <helper> <folder>"""

import os
import pathlib
import subprocess
import sys
import time

import win32api
import win32event
import win32process

import screen
from peer import Peer
from screen import find

home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat"
bo = Peer(pathlib.Path(sys.argv[1]).resolve(), pathlib.Path(sys.argv[2]).resolve(), "bo")
box = bo.sub("list")
chat = [r for r in bo.wait(box, lambda d: d.get("rows"))["rows"] if r.get("conversation_id")][0]["conversation_id"]


def ids(name):
    found = subprocess.run(["powershell", "-NoProfile", "-Command", "Get-CimInstance Win32_Process -Filter \"Name='" + name + "'\" | "
                            "Where-Object { $_.ExecutablePath -like '*Programs\\SZ Chat*' } | ForEach-Object { $_.ProcessId }"],
                           capture_output=True, text=True).stdout.split()
    return [int(i) for i in found]


for turn in range(3):
    if not ids("SZ Chat.exe"):
        subprocess.Popen([str(home / "SZ Chat.exe")])
    screen.window(60)
    time.sleep(5)
    screen.chat("Bo Lindgren")
    call = bo.ask("call_start", conversation_id=chat)["call_id"]  # connects the two for sure
    find(text="Online", seconds=120)
    if bo.ask("call_poll")["state"] != "idle":
        bo.ask("call_end", call_id=call)
    time.sleep(4)
    online = "Online" in screen.tree(400)
    handle = win32api.OpenProcess(0x1000 | 0x100000, False, ids("szchat-helper.exe")[0])
    began = time.monotonic()
    subprocess.Popen([str(home / "SZ Chat.exe"), "--quit"])
    ended = win32event.WaitForSingleObject(handle, 20000) == 0
    print("RESULT quit while connected:", online, "; helper ended:", ended, "after", round(time.monotonic() - began, 2),
          "s with code", hex(win32process.GetExitCodeProcess(handle) & 0xffffffff), flush=True)
    time.sleep(3)
    print("RESULT left running:", ids("SZ Chat.exe") + ids("szchat-helper.exe"), flush=True)
bo.stop()
bo.process.wait()
print("RESULT Bo's helper, asked to end while connected:", bo.process.returncode)
print("RESULT crashes that Windows noted:", subprocess.run(["powershell", "-NoProfile", "-Command",
      "@(Get-WinEvent -FilterHashtable @{LogName='Application'; ProviderName='Application Error','Application Hang','Windows Error Reporting'} "
      "-ErrorAction SilentlyContinue | Where-Object { $_.Message -match 'szchat|SZ Chat' }).Count"], capture_output=True, text=True).stdout.strip())
