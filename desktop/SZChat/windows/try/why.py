"""A linked app says why a message couldn't be sent, in few and in many words, under a short message.
The connector of plugins/ can't say that yet, so its words are put in on the way.

why.py <new installer> <helper> <folder>"""

import ctypes
import ctypes.wintypes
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
WHY = {"why": "The chat is closed.",
       "why long": "This message is longer than Parlour allows for a chat like this one. Shorten it, or send it in two parts, and please wait a minute in between."}
WHY["🙂"] = WHY["why long"]
words = {}
plain_result = friends_sink.send_result


def with_words(ipc, recipient, item):
    class Through:
        def call(self, what, **more):
            if item["status"] == "failed" and item["reply_id"] in words:
                more["text"] = more["text"].replace('"status":"failed"', '"status":"failed","words":' + json.dumps(words[item["reply_id"]]))
            return ipc.call(what, **more)
    return plain_result(Through(), recipient, item)


friends_sink.send_result = with_words


def say(*what):
    print(f"RESULT [{time.monotonic() - began:5.1f}]", *what, flush=True)


def handle(action):
    if action.kind != "message":
        return
    words[action.reply_id] = WHY.get(action.text, "")
    time.sleep(2)
    app.finish(action, "failed" if words[action.reply_id] else "sent")


app = Connector.open(work / "demo")
app.thread("max", title="Max", can_reply=True)
app.publish("max", "1", thread="Max", sender="Max", can_reply=True, text="Hello", message_timestamp_ms=int(time.time() * 1000))
threading.Thread(target=app.serve, args=(handle,), daemon=True).start()
screen.chat("Max")
find(text="Hello", seconds=60)
for text in ("fine", "why", "why long", "🙂"):
    click("composer")
    if text.isascii():
        screen.typed(text)
    else:
        subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value $env:CLIP"], env=dict(os.environ, CLIP=text), check=True)
        keyboard.send_keys("^v")
        time.sleep(0.5)
    keyboard.send_keys("{ENTER}")
    time.sleep(7)
shot("wide")
named = lambda: [p.element_info.name for p in parts() if p.is_visible() and "Not sent" in (p.element_info.name or "")]
seen_ = named()
say("said:", seen_)
handle_ = screen.window().handle
area = ctypes.wintypes.RECT()
ctypes.windll.user32.GetWindowRect(handle_, ctypes.byref(area))
ctypes.windll.user32.MoveWindow(handle_, area.left, area.top, 700, area.bottom - area.top, True)
time.sleep(2)
shot("narrow")
ctypes.windll.user32.MoveWindow(handle_, area.left, area.top, 420, area.bottom - area.top, True)
time.sleep(2)
shot("narrowest")
good = all(any(why in n for n in seen_) for why in WHY.values())
say("all steps done" if good else "FAILED: the words aren't there")
running.close()
os._exit(0 if good else 1)
