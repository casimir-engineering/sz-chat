"""A channel's notifications: the message, the click, the reply, and none for the channel in front.

channel.py <installer> <helper made for the stand-in relay> <channel key> <folder>"""

import json
import os
import pathlib
import shutil
import subprocess
import sys
import time

import screen
from peer import Peer
from screen import click, find, notices, shot, toast

installer, helper, key, work = (pathlib.Path(a).resolve() for a in sys.argv[1:5])
home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat"
work.mkdir(parents=True, exist_ok=True)


def say(*words):
    print("RESULT", *words, flush=True)


def close():
    screen.window().close()
    time.sleep(3)


relay = subprocess.Popen([sys.executable, str(pathlib.Path(__file__).with_name("relay.py")), "serve", str(key)])
print("installed", subprocess.run([str(installer), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode)
shutil.copy(helper, home / "szchat-helper.exe")
subprocess.Popen([str(home / "SZ Chat.exe")])
screen.window()
time.sleep(12)
bo = Peer(helper, work, "bo", ["feedback.v1", "chats.channels"])
bo.ask("set_name", name="Bo Lindgren")
bo.ask("channels_watch", on=True)
until = time.monotonic() + 40
while not (there := bo.ask("channels")["channels"]) and time.monotonic() < until:
    time.sleep(1)
channel = there[0]["id"]
write = lambda text: bo.ask("channel_post", channel_id=channel, text=text)

write("Good morning, everybody")
find(text="Test channel", seconds=60)
shot("listed")
screen.chat("Test channel")
find(text="Good morning, everybody", seconds=30)
time.sleep(1)
shot("channel")
before = notices()
write("While the channel is open")
find(text="While the channel is open", seconds=30)
time.sleep(5)
say("open in front: notifications before", before, "after", notices())

click("close")
close()
write("Is this one told?")
note = toast("Is this one told?")
shot("told")
print([c.element_info.name for c in note.descendants() if c.element_info.name], flush=True)
next(c for c in note.descendants() if "Is this one told?" in (c.element_info.name or "")).click_input()
time.sleep(4)
shot("clicked")
say("the click: window back:", bool(screen.windows()), "; the channel is open with the message:",
    all(t in screen.tree(400) for t in ("Test channel", "Is this one told?", "composer")))
say("notifications left after reading:", notices())

click("close")
close()
write("Shall we meet at six?")
note = toast("Shall we meet at six?")
note.descendants(control_type="Edit")[0].click_input()
screen.typed("Six is fine")
shot("replying")
next(b for b in note.descendants(control_type="Button") if b.element_info.name == "Send").click_input()
until, found = time.monotonic() + 40, []
while not found and time.monotonic() < until:
    time.sleep(1)
    found = [i for i in bo.ask("channel_items", channel_id=channel)["items"] if i["text"] == "Six is fine"]
say("the reply reached the channel:", json.dumps(found, ensure_ascii=False)[:300])
time.sleep(2)
say("notifications left after the reply:", notices())

bo.ask("feedback_send", text="The button is too small", screen="Chats", language="en", hidden=True, contact=False)
note = toast("The button is too small", 40)
say("feedback:", [c.element_info.name for c in note.descendants() if c.element_info.name])
shot("feedback-told")
bo.stop()
relay.kill()
