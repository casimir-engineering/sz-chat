"""How much of the sound arrives in calls, with two versions by turns on the same computer.

calls.py <folder> <number of calls> <name> <installer> <helper> [<name> <installer> <helper> ...]"""

import base64
import os
import pathlib
import shutil
import subprocess
import sys
import threading
import time

from pywinauto import keyboard

import screen
from peer import Peer
from screen import click, find, shot

work, calls = pathlib.Path(sys.argv[1]).resolve(), int(sys.argv[2])
versions = [sys.argv[i:i + 3] for i in range(3, len(sys.argv), 3)]
home = pathlib.Path(os.environ["LOCALAPPDATA"])
PACKET = base64.b64encode(b"\0\7" * 960).decode()


def busy():
    return subprocess.run(["powershell", "-NoProfile", "-Command", "(Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average"],
                          capture_output=True, text=True).stdout.strip()


def answer():
    try:
        find(text="Answer", seconds=30, kind="Button").click_input()
    except Exception as error:
        print("answering FAILED", type(error).__name__, error, flush=True)


for turn, (name, installer, helper) in enumerate(versions):
    code = subprocess.run([str(pathlib.Path(installer).resolve()), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode
    subprocess.Popen([str(home / "Programs" / "SZ Chat" / "SZ Chat.exe")])
    screen.window()
    time.sleep(12)
    bo = Peer(pathlib.Path(helper).resolve(), work / str(turn), "bo")
    bo.ask("set_name", name="Bo Lindgren")
    box = bo.sub("list")
    click("addFriends")
    click("friendsId")
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value $env:CLIP"], env=dict(os.environ, CLIP=bo.friends_id()), check=True)
    keyboard.send_keys("^v{ENTER}")
    asking = lambda d: [r for r in d.get("rows", []) + d.get("requests", []) for a in r.get("actions", []) if a.get("action") == "accept_request"]
    chat = asking(bo.wait(box, asking, 120))[0]["conversation_id"]
    bo.ask("accept_request", conversation_id=chat)
    time.sleep(4)
    click("closeAdd")
    screen.chat("Bo Lindgren")
    find(text="Online", seconds=120)
    time.sleep(8)
    bo.ask("call_poll")
    for number in range(calls):
        call = bo.ask("call_start", conversation_id=chat)["call_id"]
        threading.Thread(target=answer, daemon=True).start()
        began, seconds, polls, longest, last, route = None, [0] * 13, 0, 0, time.monotonic(), None
        until = time.monotonic() + 60
        while time.monotonic() < until:
            state = bo.ask("call_poll", call_id=call, **({"audio": PACKET, "video_encoders": [], "video_decoders": []} if began else {}))
            now = time.monotonic()
            if began:
                polls, longest = polls + 1, max(longest, now - last)
                seconds[min(12, int(now - began))] += len(state.get("audio", []))
            last = now
            if state["state"] == "active" and not began:
                began = now
            if state["state"] == "idle" or (began and now - began >= 12):
                break
            time.sleep(0.004)
        route = {k: v for k, v in state.items() if k not in ("audio", "video", "call_id") and isinstance(v, (str, int, float))}
        if number == 0:
            shot(f"{turn}-{name}-call")
        if state["state"] != "idle":
            bo.ask("call_end", call_id=call)
        print("RESULT", name, "call", number + 1, "frames", sum(seconds[:12]), "of 600, each second", seconds[:12], "polls", polls,
              "longest wait", round(longest * 1000), "ms, busy", busy(), "%", route, flush=True)
        time.sleep(4)
    bo.stop()
    gone = subprocess.run([str(home / "Programs" / "SZ Chat" / "unins000.exe"), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode
    time.sleep(12)
    subprocess.run(["taskkill", "/f", "/im", "SZ Chat.exe"], capture_output=True)
    subprocess.run(["taskkill", "/f", "/im", "szchat-helper.exe"], capture_output=True)
    time.sleep(1)
    shutil.rmtree(home / "SZChat")
    print(name, "installed", code, "uninstalled", gone, flush=True)
