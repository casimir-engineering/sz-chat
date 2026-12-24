"""Bo calls Ada, who answers in the window. The computer has a virtual sound cable: what plays comes back as the microphone.
Bo sends a tone and looks at what arrives from Ada's microphone."""

import base64
import json
import math
import os
import pathlib
import secrets
import struct
import subprocess
import sys
import threading
import time

import screen
from peer import Peer
from screen import click, find, shot


def tone(hertz, tick):
    return base64.b64encode(struct.pack("<960h", *(int(9000 * math.sin(2 * math.pi * hertz * (tick * 960 + i) / 48000))
                                                   for i in range(960)))).decode()


def strength(samples, hertz):
    real = sum(s * math.cos(2 * math.pi * hertz * i / 48000) for i, s in enumerate(samples))
    imag = sum(s * math.sin(2 * math.pi * hertz * i / 48000) for i, s in enumerate(samples))
    return 2 * math.hypot(real, imag) / max(1, len(samples))


bo = Peer(pathlib.Path(sys.argv[1]).resolve(), pathlib.Path(sys.argv[2]).resolve(), "bo")
box = bo.sub("list")
chat = [r for r in bo.wait(box, lambda d: d.get("rows"))["rows"] if r.get("conversation_id")][0]["conversation_id"]
bo.ask("call_poll")
if "Chats" in screen.tree(400):  # there are folders
    click(text="Chats", kind="TabItem")
screen.chat("Bo Lindgren")
began = time.monotonic()
find(text="Online", seconds=240)
print("connected after", round(time.monotonic() - began), "s", flush=True)
if not click("call", seconds=20):
    print("no call button")
time.sleep(1)
[b for b in screen.window().descendants(control_type="Button") if b.element_info.name == "Call" and b.element_info.automation_id.endswith("QPushButton")][0].click_input()
time.sleep(2)
shot("calling")
until = time.monotonic() + 30
while time.monotonic() < until:
    state = bo.ask("call_poll")
    if state["state"] != "idle":
        break
    time.sleep(0.1)
print("Ada calls:", {k: v for k, v in state.items() if k in ("state", "direction", "incoming")}, flush=True)
if state["state"] != "idle":
    bo.ask("call_end", call_id=state["call_id"])
time.sleep(4)
shot("ended")

call = bo.ask("call_start", conversation_id=chat)["call_id"]


def answer():
    try:
        button = find(text="Answer", seconds=30, kind="Button")
        shot("ringing")
        print(screen.tree(40))
        button.click_input()
        time.sleep(6)
        shot("in-call")
    except Exception as error:
        print("answering FAILED", type(error).__name__, error, flush=True)


threading.Thread(target=answer, daemon=True).start()
answered, tick, heard, began, frames = False, 0, [], None, 0
until = time.monotonic() + 60
while time.monotonic() < until:
    state = bo.ask("call_poll", call_id=call, **({"audio": tone(440, tick), "video_encoders": [], "video_decoders": []} if answered else {}))
    tick += 1
    if state["state"] == "active" and not answered:
        answered, began = True, time.monotonic()
        print("answered", flush=True)
    for frame in state.get("audio", []):
        frames += 1
        heard += struct.unpack("<960h", base64.b64decode(frame))
    if state["state"] == "idle":
        print("ended", state)
        break
    if began and time.monotonic() - began > 12:
        break
    time.sleep(0.004)
print("frames from Ada:", frames, "of about", int((time.monotonic() - (began or time.monotonic())) * 50))
if heard:
    half = heard[len(heard) // 2:]
    print("loudest", max(map(abs, half)), "440 Hz", round(strength(half[:48000], 440), 1), "other 900 Hz", round(strength(half[:48000], 900), 1))
if state["state"] != "idle":
    bo.ask("call_end", call_id=call)
time.sleep(2)
shot("after-call")
bo.stop()
