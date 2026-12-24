"""Voice messages. The computer has a virtual sound cable: what plays comes back as the microphone.

voice.py <installer> <helper> <folder>"""

import math
import os
import pathlib
import secrets
import struct
import subprocess
import sys
import threading
import time
import wave
import winsound

import imageio_ffmpeg
import numpy
import sounddevice
from pywinauto import keyboard, mouse

import screen
from peer import Peer
from screen import click, find, shot

RATE = 44100
installer, helper, work = (pathlib.Path(a).resolve() for a in sys.argv[1:4])
work.mkdir(parents=True, exist_ok=True)


def say(*words):
    print("RESULT", *words, flush=True)


def tones(path, *parts):
    """Each part: hertz, seconds."""
    sound = numpy.concatenate([9000 * numpy.sin(2 * math.pi * hertz * numpy.arange(int(RATE * s)) / RATE) for hertz, s in parts])
    with wave.open(str(path), "wb") as file:
        file.setparams((1, 2, RATE, 0, "NONE", ""))
        file.writeframes(sound.astype("<i2").tobytes())
    return str(path)


def pitches(sound, step=0.25):
    """The strongest tone in each quarter of a second, 0 where it is quiet."""
    result = []
    for at in range(0, len(sound) - int(RATE * step) + 1, int(RATE * step)):
        part = sound[at:at + int(RATE * step)].astype(float)
        if numpy.abs(part).max() < 300:
            result.append(0)
            continue
        strong = numpy.abs(numpy.fft.rfft(part * numpy.hanning(len(part))))
        result.append(round(float(strong.argmax()) / step))
    return result


def decoded(path):
    raw = subprocess.run([imageio_ffmpeg.get_ffmpeg_exe(), "-v", "error", "-i", str(path), "-f", "s16le", "-ac", "1", "-ar", str(RATE), "-"],
                         capture_output=True, check=True).stdout
    return numpy.frombuffer(raw, "<i2")


def play(path):
    threading.Thread(target=lambda: winsound.PlaySound(path, winsound.SND_FILENAME), daemon=True).start()


print("installed", subprocess.run([str(installer), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode)
subprocess.Popen([str(pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat" / "SZ Chat.exe")])
screen.window()
time.sleep(12)
bo = Peer(helper, work, "bo")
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

first, second = tones(work / "a.wav", (440, 2), (880, 2.5)), tones(work / "b.wav", (1320, 6))
click("recordVoice")
play(first)
time.sleep(2)
shot("recording")
time.sleep(1.5)
click("stopVoice")
time.sleep(1)
shot("paused")
strip = find("voiceStrip")
say("paused:", strip.element_info.name)
kept = max((pathlib.Path(os.environ["LOCALAPPDATA"])).glob("SZChat*/Outgoing/*/Voice-*.caf"), key=lambda p: p.stat().st_mtime)
say("pitches as recorded:", pitches(decoded(kept)))
time.sleep(2)
click("continueVoice")
play(second)
time.sleep(2.5)
click("stopVoice")
time.sleep(1)
kept = max((pathlib.Path(os.environ["LOCALAPPDATA"])).glob("SZChat*/Outgoing/*/Voice-*.caf"), key=lambda p: p.stat().st_mtime)
say("continued:", find("voiceStrip").element_info.name, pitches(decoded(kept)))
time.sleep(4)
# Cuts off the first fifth.
box = find("voiceStrip").element_info.rectangle
middle = (box.top + box.bottom) // 2
mouse.press("left", (box.left + 9, middle))
for i in range(1, 11):
    mouse.move((box.left + 9 + (box.right - box.left) * i // 50, middle))
    time.sleep(0.03)
mouse.release("left", (box.left + 9 + (box.right - box.left) // 5, middle))
time.sleep(0.5)
shot("cut")
click("sendVoice")


def arrived():
    return [p for p in bo.state.rglob("*") if p.is_file() and p.name.lower().startswith("voice") and p.suffix == ".m4a" and p.stat().st_size]


talk = bo.ask("open_conversation", conversation_id=chat)["subscription"]
offers = lambda d: [i["transfer_id"] for i in d.get("items", []) for a in i.get("actions", []) if i.get("transfer_id") and a.get("action") == "accept_offer"]
bo.ask("accept_offer", transfer_id=offers(bo.wait(talk, offers))[0])
until = time.monotonic() + 60
while not arrived() and time.monotonic() < until:
    time.sleep(0.5)
time.sleep(2)
shot("sent")
if arrived():
    sound = decoded(arrived()[0])
    say("Bo has", arrived()[0].name, arrived()[0].stat().st_size, "bytes,", round(len(sound) / RATE, 2), "s", pitches(sound))
else:
    say("NOTHING arrived with Bo")

# One from Bo, as a phone makes it, listened to at each speed. The cable is recorded meanwhile.
phone = work / "Voice-1.m4a"
subprocess.run([imageio_ffmpeg.get_ffmpeg_exe(), "-v", "error", "-y", "-i", tones(work / "c.wav", (600, 3), (1000, 3)), "-c:a", "aac", "-b:a", "64k", str(phone)], check=True)
bo.ask("send_files", conversation_id=chat, client_token=secrets.token_hex(16), files=[{"path": str(phone), "display_name": phone.name}])
find("voiceMessage", seconds=60)
click(text="Accept", kind="Button")
time.sleep(1)
[b for b in screen.window().descendants(control_type="Button") if b.element_info.name == "Accept" and b.element_info.automation_id.endswith("QPushButton")][0].click_input()
time.sleep(4)
shot("received")
for device in sounddevice.query_devices():
    print(device["name"], device["max_input_channels"], device["max_output_channels"], device["default_samplerate"])


def listen(seconds):
    return sounddevice.rec(int(seconds * RATE), samplerate=RATE, channels=1, dtype="int16")


def button():
    return [b for b in screen.window().descendants(control_type="Button") if (b.element_info.automation_id or "").split(".")[-1] == "playVoice"][-1]


for speed in ("1", "1.5", "2"):
    heard = listen(7.5)
    time.sleep(0.3)
    button().click_input()
    began = time.monotonic()
    time.sleep(0.6)
    if speed == "1":
        shot("playing")
    while button().element_info.name == "Pause" and time.monotonic() - began < 9:
        time.sleep(0.05)
    took = time.monotonic() - began
    sounddevice.wait()
    say("speed", speed, "took", round(took, 1), "s, heard", pitches(heard[:, 0]))
    if speed != "2":
        button().click_input()
        time.sleep(0.4)
        click("voiceSpeed")
        while button().element_info.name == "Pause":
            time.sleep(0.2)
        time.sleep(0.5)
shot("end")
bo.stop()
