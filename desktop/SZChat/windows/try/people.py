"""Two people and a second device: Ada uses the SZ Chat window, Bo and Ada's laptop are driven directly."""

import json
import os
import pathlib
import secrets
import subprocess
import sys
import time

from PIL import Image, ImageDraw
from pywinauto import keyboard

import screen
from peer import Peer
from screen import click, find, shot, typed

helper = pathlib.Path(sys.argv[1]).resolve()
work = pathlib.Path(sys.argv[2]).resolve()
work.mkdir(parents=True, exist_ok=True)
began = time.monotonic()


def say(*words):
    print(f"[{time.monotonic() - began:6.1f}]", *words, flush=True)
    if os.environ.get("PROBE"):  # When Windows' notifications stop to take what is typed.
        from toast import probe
        probe(str(words[0]))


def rows(data):
    return data.get("rows", [])


def paste(text):
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value $env:CLIP"],
                   env=dict(os.environ, CLIP=text), check=True)
    keyboard.send_keys("^v")
    time.sleep(0.5)


def texts(data):
    return [json.dumps(item, ensure_ascii=False) for item in data.get("items", [])]


bo = Peer(helper, work, "bo")
bo.ask("set_name", name="Bo Lindgren")
bo.ask("set_picture", picture=screen.choice(screen.photo((40, 150, 60), (150, 60, 200))))
box = bo.sub("list")
early = bo.wait(box, lambda d: d.get("footer", {}).get("friends_id"))["footer"]["friends_id"]
bo_id = bo.friends_id()
say("Bo is there; the host kept the ID first shown:", bo_id == early)

sidebar = screen.tree()
open("shots/tree.txt", "w", encoding="utf-8").write(sidebar)
find("addFriends")
click("addFriends")
find("friendsId")
shot("add")
own = find("ownId").element_info.name
click("friendsId")
paste(bo_id)
keyboard.send_keys("{ENTER}")
time.sleep(2)
shot("asked")
wanted = lambda d: [r for r in rows(d) + d.get("requests", []) for a in r.get("actions", []) if a.get("action") == "accept_request"]
found = bo.wait(box, wanted, 120)
request = wanted(found)[0]
say("Bo has the request", request.get("title"))
bo.ask("accept_request", conversation_id=request["conversation_id"])
chat = request["conversation_id"]
time.sleep(4)
shot("accepted")

view = bo.ask("open_conversation", conversation_id=chat)["subscription"]
click("closeAdd")
say("Bo's photo is on the screen:", screen.shows((40, 150, 60), (150, 60, 200)))
shot("chats")
screen.chat("Bo Lindgren")
time.sleep(1)
shot("chat")
click("composer") if find("composer", seconds=8) else None
paste("Hello Bo, 你好，世界 👋")
keyboard.send_keys("{ENTER}")
bo.wait(view, lambda d: any("你好，世界" in t for t in texts(d)), 90)
say("Bo reads Ada's message")

bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="明天见! See you tomorrow.")
find(text="See you tomorrow", seconds=60)
say("Ada reads Bo's message")

photo = work / "Harbour.jpg"
image = Image.effect_mandelbrot((1600, 1000), (-2, -1.2, 1, 1.2), 90).convert("RGB")
ImageDraw.Draw(image).rectangle((40, 40, 420, 200), fill=(230, 90, 40))
image.save(photo, quality=88)
note = work / "清单 list.pdf"
note.write_bytes(b"%PDF-1.4\n" + secrets.token_bytes(3_000_000))
bo.ask("send_files", conversation_id=chat, client_token=secrets.token_hex(16),
       files=[{"path": str(photo), "display_name": photo.name}, {"path": str(note), "display_name": note.name}])
downloads = pathlib.Path(os.environ["USERPROFILE"]) / "Downloads"
find(text="Accept", kind="Button", seconds=60)
time.sleep(1)
shot("offered")
time.sleep(4)
say("the photo came by itself:", any("Picture Harbour.jpg" == (w.element_info.name or "") for w in screen.parts()))
click(text="Accept", kind="Button")
time.sleep(1)
shot("accepting")
asked = [b for b in screen.window().descendants(control_type="Button") if b.element_info.name == "Accept"]
if asked:
    asked[0].click_input()
until = time.monotonic() + 120
while time.monotonic() < until and not (downloads / note.name).exists():
    time.sleep(0.5)
time.sleep(1)
shot("files")
got = downloads / note.name
say(note.name, "in Downloads:", got.exists() and got.read_bytes() == note.read_bytes())
try:
    say("  marked:", open(str(got) + ":Zone.Identifier").read().split())
except OSError as error:
    say("  not marked", error)

back = work / "From Ada.zip"
back.write_bytes(secrets.token_bytes(5_000_000))
subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -LiteralPath $env:CLIP"],
               env=dict(os.environ, CLIP=str(back)), check=True)
click("composer")
keyboard.send_keys("^v")
time.sleep(1)
shot("attached")
keyboard.send_keys("{ENTER}")


def arrived():
    return [p for p in bo.state.rglob("*") if p.is_file() and p.stat().st_size == back.stat().st_size]


until = time.monotonic() + 90
while time.monotonic() < until and not arrived():
    try:
        bo.next(time.monotonic() + 1)
    except TimeoutError:
        pass
    for item in bo.views.get(view, {}).get("items", []):
        if item.get("transfer_id") and any(a.get("action") == "accept_offer" for a in item.get("actions", [])):
            bo.ask("accept_offer", transfer_id=item["transfer_id"])
time.sleep(3)
say("Ada's file with Bo:", bool(arrived()) and arrived()[0].read_bytes() == back.read_bytes())
shot("sent")

say("second device")
laptop = Peer(helper, work, "laptop")
join = laptop.sub("join")
laptop.ask("join_profile", friends_id=own)
for name in ("joinRequest", "approve_join"):
    shot("join")
    click(name, seconds=90)
time.sleep(2)
shot("join-code")
code = "".join(c for c in find("joinCode", seconds=30).element_info.name if c.isdigit())
state = laptop.wait(join, lambda d: (d.get("code_field") or {}).get("enabled"), 60)
laptop.ask("enter_join_code", code=code)
laptop.wait(join, lambda d: d.get("state") == "joined", 60)
say("the laptop uses Ada's profile")
inbox = laptop.sub("list")
laptop.wait(inbox, lambda d: any("Bo Lindgren" in json.dumps(r) for r in rows(d)), 90)
say("the laptop has the chat with Bo")
click("devicesDone")
click("closeProfile")
screen.chat("Bo Lindgren")
bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="To both your devices")
find(text="To both your devices", seconds=60)
there = [r for r in rows(laptop.views[inbox]) if "Bo Lindgren" in json.dumps(r)][0]["conversation_id"]
seen = laptop.ask("open_conversation", conversation_id=there)["subscription"]
laptop.wait(seen, lambda d: any("To both your devices" in t for t in texts(d)), 90)
say("Bo's next message is on both of Ada's devices")
time.sleep(1)
shot("devices")

other = work / "Only on the laptop.zip"
other.write_bytes(secrets.token_bytes(4_000_000))
laptop.ask("send_files", conversation_id=there, client_token=secrets.token_hex(16), files=[{"path": str(other), "display_name": other.name}])
screen.chat("Bo Lindgren")
find(text="Only on the laptop", seconds=60)
click("menu")
click("devices")
click("copyFromDevices", seconds=60)
time.sleep(1)
shot("copying")
until = time.monotonic() + 60
while time.monotonic() < until and "Everything is copied" not in screen.tree(400):
    time.sleep(1)
shot("copied")
say("all copied here:", "Everything is copied" in screen.tree(400))
low = find("devicesDone").element_info.rectangle.top
beside = [b for b in screen.window().descendants(control_type="Button") if b.element_info.automation_id.endswith("feedback") and abs(b.element_info.rectangle.top - low) < 20]
say("feedback buttons in the dialog:", len(beside))
beside[0].click_input()
time.sleep(1.5)
shot("feedback-over-dialog")
keyboard.send_keys("{ESC}")
time.sleep(1)
click("devicesDone")
click("closeProfile")
screen.chat("Bo Lindgren")

say("in the background")
screen.window().close()
time.sleep(2)
shot("closed")
bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="Are you still there?")
time.sleep(9)
shot("notified")
subprocess.Popen([os.path.join(os.environ["LOCALAPPDATA"], "Programs", "SZ Chat", "SZ Chat.exe")])
time.sleep(3)
shot("again")
print(subprocess.run(["tasklist"], capture_output=True, text=True, errors="replace").stdout.count("SZ Chat.exe"), "SZ Chat running")
laptop.stop()
bo.stop()
