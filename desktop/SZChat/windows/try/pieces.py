"""An update fetched from three sources at once: all quick, one slow, one standing still, one without the file, one with
wrong bytes, one that doesn't know parts, and broken off in the middle.

pieces.py <trial>: the installer with the lower number has to be able to install the other one"""

import http.server
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import threading
import time

import screen
from screen import click, find, shot

NAME = "SZChat-windows-x64"
trial = pathlib.Path(sys.argv[1]).resolve()
old, new = sorted(p.name for p in trial.iterdir() if p.name.isdigit())
home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat"
package, feed = (trial / new / f"{NAME}.exe").read_bytes(), (trial / f"{NAME}.json").read_bytes()
PORTS = 8471, 8472, 8473
speeds, sent, asked = {}, {}, {}
guard = threading.Lock()


class Source(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def answer(self, code, body=b"", **more):
        self.send_response(code)
        for k, v in more.items():
            self.send_header(k.replace("_", "-"), v)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()

    def do_GET(self):
        port = self.server.server_port
        try:
            if self.path.endswith(".json"):
                self.answer(200, feed)
                self.wfile.write(feed)
                return
            how = speeds[port]
            with guard:
                asked[port] += 1
            if how == "missing":
                return self.answer(404)
            part = re.fullmatch(r"bytes=(\d+)-(\d+)", self.headers.get("Range", ""))
            if part and how != "whole":
                first, last = int(part[1]), min(int(part[2]), len(package) - 1)
                body = package[first:last + 1]
                self.answer(206, body, Content_Range=f"bytes {first}-{last}/{len(package)}")
            else:
                body = package
                self.answer(200, body)
            for at in range(0, len(body), 16384):
                while speeds[port] == 0:
                    time.sleep(0.2)
                now = speeds[port]
                piece = body[at:at + 16384]
                self.wfile.write(bytes(len(piece)) if now == "wrong" else piece)
                with guard:
                    sent[port] += len(piece)
                time.sleep(len(piece) / 1000 / (now if isinstance(now, int) else 3000))
        except OSError:
            pass


for port in PORTS:
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), Source)
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()


def label():
    return find("appUpdate").element_info.name


def leave():
    subprocess.run([str(home / "SZ Chat.exe"), "--quit"], timeout=30)
    time.sleep(3)


def begin(how):
    for port, one in zip(PORTS, how):
        speeds[port], sent[port], asked[port] = one, 0, 0
    subprocess.Popen([str(home / "SZ Chat.exe")])
    screen.window()
    time.sleep(2)
    click("menu")
    if not label().startswith(("Checking", "Downloading", "Restart")):
        click("appUpdate")


def follow(words, seconds):
    seen, start = [], time.monotonic()
    while time.monotonic() - start < seconds:
        now = label()
        if not seen or seen[-1] != now:
            seen.append(now)
        if any(w in now for w in words):
            break
        time.sleep(0.2)
    few = seen if len(seen) < 9 else seen[:4] + ["…"] + seen[-4:]
    print("RESULT   ", round(time.monotonic() - start, 1), "s", few, "KB from each:", [sent[p] // 1000 for p in PORTS], "asked:", [asked[p] for p in PORTS], flush=True)
    return seen[-1]


def forget():
    """As if nothing had been fetched yet."""
    for kept in pathlib.Path(os.environ["LOCALAPPDATA"]).rglob("updates"):
        if kept.is_dir() and any(f.name[:64].isalnum() and len(f.name) > 64 for f in kept.iterdir()):
            shutil.rmtree(kept)


failed = []
print("RESULT installed", subprocess.run([str(trial / old / f"{NAME}.exe"), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode, "size", len(package) // 1000, "KB", flush=True)
time.sleep(3)
leave()
TRIES = (("all quick", (2000, 2000, 2000)), ("the first slow", (60, 2000, 2000)), ("the first stands still", (0, 2000, 2000)),
         ("the first without the file", ("missing", 2000, 2000)), ("one with wrong bytes", (2000, "wrong", 2000)),
         ("nobody knows parts", ("whole", "whole", "whole")), ("only one there", (2000, "missing", "missing")))
for name, how in TRIES:
    forget()
    print("RESULT", name, flush=True)
    try:
        begin(how)
        if "Restart" not in follow(["Retry", "Restart"], 120):
            failed.append(name)
            shot("failed")
    except Exception as e:
        failed.append(f"{name} {e!r}")
        shot("failed")
    leave()
forget()
print("RESULT broken off in the middle", flush=True)
begin((500, 500, 500))
follow([f"· {n}%" for n in range(30, 90)], 90)
shot("downloading")
leave()
print("RESULT    goes on after a new start", flush=True)
begin((2000, 2000, 2000))
if "Restart" not in follow(["Retry", "Restart"], 60):
    failed.append("going on")
shot("ready")
click("appUpdate")
time.sleep(1)
[w for w in screen.window().descendants(control_type="Button") if w.element_info.name == "Restart"][-1].click_input()
time.sleep(4)
import win32api
version = lambda: win32api.GetFileVersionInfo(str(home / "SZ Chat.exe"), "\\")["FileVersionLS"] & 65535
until = time.monotonic() + 60
while time.monotonic() < until and not (version() == int(new) and screen.windows()):
    time.sleep(0.5)
print("RESULT now", version(), "window back:", bool(screen.windows()), flush=True)
if version() != int(new):
    failed.append("installing")
print("RESULT FAILED: " + ", ".join(failed) if failed else "RESULT all steps done", flush=True)
os._exit(0)
