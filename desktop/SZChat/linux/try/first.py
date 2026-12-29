"""One round with a throwaway profile, Ada's, in the window, and another, Bo's, driven directly.

first.py <SZChat-linux-x64.AppImage> <helper> <folder>"""

import json
import os
import pathlib
import secrets
import subprocess
import sys
import time
import traceback

import qrcode
from PIL import Image, ImageDraw

import screen
from peer import Peer
from screen import Program, chat, clip, click, find, keys, paste, say, shot

package, helper, work = (pathlib.Path(a).resolve() for a in sys.argv[1:4])
work.mkdir(parents=True, exist_ok=True)
home = pathlib.Path.home()
bad = []


def step(name):
    def wrap(work):
        try:
            say(name, "->", work())
        except Exception as error:
            bad.append(name)
            shot("failed-" + name.replace(" ", "-"))
            say(name, "FAILED", type(error).__name__, str(error)[:200])
            traceback.print_exc()
    return wrap


def texts(data):
    return [json.dumps(item, ensure_ascii=False) for item in data.get("items", [])]


def coded(text, path):
    qrcode.make(text).save(path)
    return path.read_bytes()


def run(*command):
    return subprocess.run(command, capture_output=True, text=True).stdout


program = Program(package)
find("addFriends", seconds=60)
time.sleep(4)
shot("start")
(screen.OUT / "tree.txt").write_text(screen.tree())
say("starts; helper runs:", "szchat-helper" in run("ps", "-eo", "args"))

bo = Peer(helper, work, "bo")
bo.ask("set_name", name="Bo Lindgren")
box = bo.sub("list")
bo_id = bo.friends_id()
state = {}


@step("become friends")
def _():
    click("addFriends")
    find("friendsId")
    time.sleep(1)
    shot("add")
    click("friendsId")
    paste(bo_id)
    keys("Return")
    wanted = lambda d: [r for r in d.get("rows", []) + d.get("requests", []) for a in r.get("actions", []) if a.get("action") == "accept_request"]
    state["chat"] = wanted(bo.wait(box, wanted, 120))[0]["conversation_id"]
    bo.ask("accept_request", conversation_id=state["chat"])
    state["view"] = bo.ask("open_conversation", conversation_id=state["chat"])["subscription"]
    time.sleep(4)
    click("closeAdd")
    chat("Bo Lindgren")
    shot("chat")


@step("message both ways")
def _():
    click("composer")
    paste("Hello Bo, 你好，世界 👋")
    keys("Return")
    bo.wait(state["view"], lambda d: any("你好，世界" in t for t in texts(d)), 90)
    bo.ask("send_message", conversation_id=state["chat"], client_token=secrets.token_hex(16), text="明天见! See you tomorrow.")
    find(text="See you tomorrow", seconds=60)
    shot("messages")
    return "both read"


@step("photo and file")
def _():
    photo, note = work / "Harbour.jpg", work / "清单 list.pdf"
    image = Image.effect_mandelbrot((1600, 1000), (-2, -1.2, 1, 1.2), 90).convert("RGB")
    ImageDraw.Draw(image).rectangle((40, 40, 420, 200), fill=(230, 90, 40))
    image.save(photo, quality=88)
    note.write_bytes(b"%PDF-1.4\n" + secrets.token_bytes(3_000_000))
    bo.ask("send_files", conversation_id=state["chat"], client_token=secrets.token_hex(16),
           files=[{"path": str(p), "display_name": p.name} for p in (photo, note)])
    click(text="Accept", role="button", seconds=60)
    until = time.monotonic() + 90
    while time.monotonic() < until and not (home / "Downloads" / note.name).exists():
        time.sleep(0.5)
    time.sleep(3)
    shot("files")
    got = home / "Downloads" / note.name
    back = work / "From Ada.zip"
    back.write_bytes(secrets.token_bytes(3_000_000))
    clip(back.as_uri() + "\r\n", "text/uri-list")
    click("composer")
    keys("ctrl+v")
    time.sleep(1)
    keys("Return")
    until = time.monotonic() + 90
    arrived = []
    while time.monotonic() < until and not arrived:
        try:
            bo.next(time.monotonic() + 1)
        except TimeoutError:
            pass
        for item in bo.views.get(state["view"], {}).get("items", []):
            if item.get("transfer_id") and any(a.get("action") == "accept_offer" for a in item.get("actions", [])):
                bo.ask("accept_offer", transfer_id=item["transfer_id"])
        arrived = [p for p in bo.state.rglob("*") if p.is_file() and p.stat().st_size == back.stat().st_size]
    return f"to Ada {got.exists() and got.read_bytes() == note.read_bytes()}, to Bo {bool(arrived)}"


@step("code from a pasted picture")
def _():
    clip(coded("https://example.org/a-made-up-code", work / "code.png"), "image/png")
    click("scan")
    find("scanPaste")
    shot("scan")
    click("scanPaste")
    time.sleep(2)
    shot("scanned")
    found = any("example.org" in p.name for p in screen.parts())
    keys("Escape")
    return found


@step("code from the camera")
def _():
    if not pathlib.Path("/dev/video0").exists():
        return "no camera on this machine"
    click("scan")
    click("scanCamera")
    time.sleep(1.0)
    shot("camera")
    time.sleep(5)
    shot("camera-found")
    found = any("example.net" in p.name for p in screen.parts())
    keys("Escape")
    time.sleep(1)
    keys("Escape")
    return found


@step("voice message")
def _():
    click("composer")
    click("recordVoice")
    time.sleep(3)
    shot("recording")
    click("sendRecording")
    bo.wait(state["view"], lambda d: any("Voice-" in t for t in texts(d)), 60)
    time.sleep(2)
    shot("voice")
    return "arrived"


@step("notification")
def _():
    run("xdotool", "getactivewindow", "windowclose")
    time.sleep(2)
    shot("closed")
    alive = program.process.poll() is None
    bo.ask("send_message", conversation_id=state["chat"], client_token=secrets.token_hex(16), text="Are you still there?")
    time.sleep(6)
    shot("notified")
    log = pathlib.Path(os.environ.get("NOTICES", "/dev/null")).read_text(errors="replace")
    return f"still runs {alive}, shown {'Are you still there?' in log}"


@step("link")
def _():
    entry = home / ".local/share/applications/app.shenzhen.szchat.desktop"
    say("entry:", entry.read_text().replace("\n", " | "))
    say("handler:", run("xdg-mime", "query", "default", "x-scheme-handler/szchat").strip())
    link = ("szchat://connect?v=1&id=" + bo_id + "&source=made.up&name=Made-up%20app&code=" + "0a" * 16 + "&key=" + "k" * 32)
    subprocess.Popen(["xdg-open", link], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(6)
    shot("link")
    found = any("Made-up app" in p.name for p in screen.parts())
    keys("Escape")
    return found


@step("secrets")
def _():
    return run("secret-tool", "search", "--all", "xdg:schema", "app.shenzhen.szchat").count("[/") or \
        [p.name for p in (home / ".local/share/SZChat").rglob("Secrets/*")]


@step("restart")
def _():
    program.stop(package)
    Program(package)
    chat("Bo Lindgren", 60)
    find(text="See you tomorrow", seconds=30)
    shot("restarted")
    return "the chat is there"


@step("settings")
def _():
    click("menu")
    time.sleep(1)
    shot("menu")
    (screen.OUT / "tree-menu.txt").write_text(screen.tree())
    if find("menuProfile", seconds=2, must=False):
        click("menuProfile")
    time.sleep(1.5)
    shot("profile")
    update = find("appUpdate", seconds=5, must=False)
    say("update button:", update and update.name)
    start = find("startWithWindows")
    click("startWithWindows")
    say("sign-in:", start.name, (home / ".config/autostart/app.shenzhen.szchat.desktop").exists())


bo.stop()
subprocess.run([str(package), "--quit"], timeout=30)
time.sleep(3)
say("left running:", run("ps", "-eo", "args").count("szchat"))
say("BAD:" if bad else "ALL GOOD", bad)
