"""A linked app that needs the person: the card, its notification, the click, and that it goes when it is done.
The connector of plugins/ doesn't say this yet, so its helper sends the record as the protocol has it.

needs.py <new installer> <helper> <folder>"""

import json
import os
import pathlib
import subprocess
import sys
import time

new, helper, work = (pathlib.Path(a).resolve() for a in sys.argv[1:4])
work.mkdir(parents=True, exist_ok=True)
sys.argv = ["linked.py", str(helper), str(work)]
subprocess.run([str(new), "/VERYSILENT", "/SUPPRESSMSGBOXES"])
home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat"
subprocess.Popen([str(home / "SZ Chat.exe")], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
source = pathlib.Path(__file__).with_name("linked.py").read_text(encoding="utf-8")
__file__ = str(pathlib.Path(__file__).with_name("linked.py"))
import screen
screen.window(60)
time.sleep(12)
exec(compile(source[:source.index('app = Connector.open(work / "demo")')], "linked.py", "exec"))
from screen import parts

began = time.monotonic()
app = Connector.open(work / "demo")
app.thread("room", title="Weekend 周末", group=True, can_reply=True, features=("photo", "quote", "react"))
app.publish("room", "1", thread="Weekend 周末", sender="Mei", sender_id="mei", group=True, can_reply=True, text="Hello",
            message_timestamp_ms=int(time.time() * 1000))
taps, asked = [], store.asked


def hear(item, device):
    if item.get("action") == "resolve" or not item.get("thread_id"):
        # Handed over again and again until it is answered, which nobody does here: one number is one click.
        if item["reply_id"] not in [t[0] for t in taps]:
            taps.append((item["reply_id"], round(time.monotonic() - began, 1), item.get("event_id")))
        return None
    return asked(item, device)


store.asked = hear


def say(*words):
    print(f"RESULT [{time.monotonic() - began:5.1f}]", *words, flush=True)


def need(key, **inner):
    ms = int(time.time() * 1000)
    record = {"kind": "app", "source": store.source, "event_id": key, "timestamp_ms": ms, "app_name": "Example Chat", "rev": ms,
              "alert": True, "needs_you": {"id": key, "rev": ms, **inner}}
    if inner.get("done"):
        record.pop("alert")
    conversation = store.devices()[0]["conversation"]
    running._job(lambda: friends_sink.send_events(running.ipc, conversation, [record]))


def card():
    return [w.element_info.name for w in parts() if w.is_visible() and any(k in (w.element_info.name or "") for k in ("Example Chat needs you", "Confirm on your phone", "Ask my phone again"))]


def wait(check, seconds):
    began = time.monotonic()
    while time.monotonic() - began < seconds:
        if check():
            return round(time.monotonic() - began, 1)
        time.sleep(0.3)
    return None


WORDS = dict(title="Example Chat needs you to sign in again", text="Tap to open Example Chat, then confirm the sign-in there.",
             text_desktop="Confirm on your phone. Until then no messages come in or go out.", open="szchat-demo://")
find(text="Weekend", seconds=60)
time.sleep(4)
shot("before")
need("s1", **WORDS)
say("card after", wait(card, 30), "s:", card())
time.sleep(1)
shot("card")
say("notifications kept while the window is in front:", screen.notices())
click("answerNeed")
say("a click reaches the connector after", wait(lambda: taps, 30), "s:", taps)
shot("asked")
time.sleep(8)
say("taps after 8 more seconds:", len(taps))
need("s1", done=True)
say("done; card gone after", wait(lambda: not card(), 30), "s")

screen.window().close()
time.sleep(3)
need("s2", **WORDS)
try:
    note = screen.toast("Example Chat needs you", 30)
    shot("notification")
    say("notification:", [c.element_info.name for c in note.descendants() if c.element_info.name])
    before = len(taps)
    [c for c in note.descendants() if "Example Chat needs you" in (c.element_info.name or "")][-1].click_input()
    say("window back:", bool(screen.window(20)))
    say("the click asked the phone after", wait(lambda: len(taps) > before, 20), "s:", taps[before:])
    time.sleep(2)
    shot("after-notification")
    say("card:", card())
except Exception as error:
    shot("no-notification")
    say("FAILED notification", repr(error))
    subprocess.Popen([str(home / "SZ Chat.exe")])
    time.sleep(4)
need("s2", done=True)
say("done; card gone after", wait(lambda: not card(), 30), "s; notifications left:", screen.notices())
shot("done")


# Whether the link to the person's computer works: the line above the chats and the dot on the tab.
LINES = ("Connected", "Reconnecting", "No new messages")


def line():
    return [w.element_info.name for w in parts() if w.is_visible() and (w.element_info.name or "").startswith(LINES)]


def tab():
    return [w.element_info.name for w in parts(control_type="TabItem")]


def link(name, word, seconds):
    say(name, wait(lambda: any(n.startswith(word) for n in line()), seconds), "s:", line(), tab())
    shot(name.replace(" ", "-"))


screen.press(text="Example Chat", kind="TabItem")
link("link ok", "Connected", 60)
running.close()
subprocess.run(["powershell", "-NoProfile", "-Command", "Get-Process szchat-helper | Where-Object Path -eq $env:ONLY | Stop-Process -Force"],
               env=dict(os.environ, ONLY=str(helper)))
link("computer gone", "Reconnecting", 90)
link("two minutes later", "No new messages", 180)
running = hub.Hub(folder, store, helper)
running.thread.start()
link("computer back", "Connected", 120)
say("notifications:", screen.notices())
say("all steps done")
running.close()
os._exit(0)
