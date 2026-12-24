"""An app connected with a code: a chat with a card and stickers. The connector of plugins/ is for macOS and Linux; here a copy
of it runs with what Windows does differently put in its place."""

import _winapi
import msvcrt
import os
import pathlib
import shutil
import socket
import subprocess
import sys
import threading
import time
import types
from http.server import ThreadingHTTPServer

import qrcode
from PIL import Image, ImageDraw
from pywinauto import keyboard

import screen
from screen import click, find, shot

helper, work = pathlib.Path(sys.argv[1]).resolve(), pathlib.Path(sys.argv[2]).resolve()
code = work / "connector"
shutil.copytree(pathlib.Path(__file__).resolve().parents[4] / "plugins", code)
for name, old, new in (
        ("base.py", " or stat.S_IMODE(info.st_mode) & 0o077", ""),
        ("bridge.py", " and not st.st_mode & 0o077", ""),
        ("friends-sink/friends_sink.py", " or stat.S_IMODE(info.st_mode) & 0o077", ""),
        ("friends-sink/friends_sink.py", "stat.S_IMODE(marker.stat().st_mode) != 0o600 or ", ""),
        ("friends-sink/friends_sink.py", 'os.name != "posix"', "False"),
        ("friends-sink/friends_sink.py", "env = sanitized_env(profile, state)", 'env = dict(os.environ, SZFRIENDS_STATE_DIR=str(state))')):
    text = (code / name).read_text(encoding="utf-8")
    assert old in text, (name, old)
    (code / name).write_text(text.replace(old, new), encoding="utf-8")


class Pipe:
    """As much of a socket as friends_sink.py uses."""
    limit, file = 10, None

    def settimeout(self, seconds):
        self.limit = seconds

    def connect(self, path):
        address = pathlib.Path(path).with_name("helper.pipe")
        try:
            self.file = open(address.read_text().strip(), "r+b", buffering=0)
        except OSError:
            raise ConnectionRefusedError from None

    def sendall(self, data):
        while data:
            data = data[self.file.write(data):]

    def recv(self, size):
        until = time.monotonic() + self.limit
        while not (there := _winapi.PeekNamedPipe(msvcrt.get_osfhandle(self.file.fileno()), 0)[0]):
            if time.monotonic() > until:
                raise socket.timeout
            time.sleep(0.01)
        return self.file.read(min(size, there))

    def close(self):
        if self.file:
            self.file.close()


sys.modules["fcntl"] = types.SimpleNamespace(flock=lambda *_: None, LOCK_EX=0, LOCK_NB=0)
os.getuid = os.geteuid = lambda: 0
os.O_NOFOLLOW = os.O_NONBLOCK = os.O_DIRECTORY = 0
plain = os.open
os.open = lambda path, flags, *rest, **more: plain(path, flags | os.O_BINARY, *rest, **more)
sys.path[:0] = [str(code), str(code / "friends-sink")]
import base
import bridge
import friends_sink
import hub
from connector import Card, Connector, Media
from store import Store

friends_sink.socket = types.SimpleNamespace(AF_UNIX=0, SOCK_STREAM=0, socket=lambda *_: Pipe(), timeout=socket.timeout)
folder = base.Base(work / "demo", create=True)
about = folder.prepare("demo", "Example Chat")
folder.save(dict(about, host=bridge.HOST, port=bridge.PORT))
store = Store(folder.queue, bridge.read_key(folder.key), "demo", about)
running = hub.Hub(folder, store, helper)
server = ThreadingHTTPServer((bridge.HOST, bridge.PORT), hub.Handler)
server.daemon_threads = True
server.queue, server.hub, server.ready, server.codes_key = store, running, running.ready, folder.read_codes_key()
running.thread.start()
threading.Thread(target=server.serve_forever, daemon=True).start()

shown = running.create()
picture = work / "connect.png"
qrcode.make(shown["link"]).save(str(picture))
subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -LiteralPath $env:CLIP"], env=dict(os.environ, CLIP=str(picture)), check=True)
click("scan")
time.sleep(1)
click("scanPaste")
time.sleep(2)
shot("connect")
[b for b in screen.window().descendants(control_type="Button") if b.element_info.name == "Connect"][0].click_input()
until = time.monotonic() + 90
while running.code(shown["id"])["state"] != "connected" and time.monotonic() < until:
    time.sleep(0.5)
print("connected with the code:", running.code(shown["id"])["state"], flush=True)

app = Connector.open(work / "demo")
image = work / "card.jpg"
Image.effect_mandelbrot((600, 400), (-2, -1.2, 1, 1.2), 90).convert("RGB").save(image)
frames = []
for step in range(8):
    frame = Image.new("RGB", (240, 240), "white")
    ImageDraw.Draw(frame).ellipse((20 + step * 15, 60, 120 + step * 15, 160), fill=(230, 90, 40))
    frames.append(frame)
moving = work / "ball.gif"
frames[0].save(moving, save_all=True, append_images=frames[1:], duration=120, loop=0)
still = work / "square.png"
square = Image.new("RGBA", (240, 240), (0, 0, 0, 0))
ImageDraw.Draw(square).rounded_rectangle((30, 30, 210, 210), 40, fill=(40, 120, 220, 255))
square.save(still)
app.icon(image, scheme="szchat-demo")
app.thread("room", title="Weekend 周末", group=True, can_reply=True, features=("photo", "quote", "react"))


def say(key, **what):
    app.publish("room", key, thread="Weekend 周末", sender="Mei", sender_id="mei", group=True, can_reply=True,
                message_timestamp_ms=int(time.time() * 1000), **what)


say("1", text="Look at this")
say("2", card=Card("Harbour walk on Saturday", description="Meet at ten at the ferry pier. Bring water.", site="Example",
                   url="https://example.com/walk", picture=image))
say("3", card=Card("Red packet", kind="app", site="Mini app", open="szchat-demo://"))
say("4", media=Media.of(moving, sticker=True))
say("5", media=Media.of(still, sticker=True))


def handle(action):
    print("asked for:", action.kind, flush=True)
    if action.kind == "fetch":
        app.give(action, pathlib.Path(action.media.ref).read_bytes())
    elif action.kind == "message":
        print("reply arrived:", action.text, flush=True)
        app.finish(action, "sent", message_id="own-" + action.reply_id)


threading.Thread(target=app.serve, args=(handle,), daemon=True).start()
click(text="Weekend 周末", seconds=60)
find(text="Harbour walk", seconds=60)
time.sleep(5)
shot("linked")
time.sleep(0.5)
shot("linked-later")
click("composer")
screen.typed("See you there")
keyboard.send_keys("{ENTER}")
time.sleep(6)
shot("linked-reply")
print(screen.tree(120))
running.close()
