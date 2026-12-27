"""The published 84 with a linked chat in it, and the new version over it: what was there is still there.

from84.py <new installer> <helper> <folder>"""

import hashlib
import pathlib
import subprocess
import sys
import urllib.request

given = list(sys.argv)
new = pathlib.Path(given[1]).resolve()
old = pathlib.Path("84.exe").resolve()
urllib.request.urlretrieve("https://github.com/casimir-engineering/sz-chat/releases/download/v0.5.0-preview.238/SZChat-windows-x64.exe", old)
assert hashlib.sha256(old.read_bytes()).hexdigest() == "fec54bfaaca67ac6fddfe8b7c1227c9934ad054a5eb3d944b8275e59c1a73572"
sys.argv[1] = str(old)
source = pathlib.Path(__file__).with_name("needs.py").read_text(encoding="utf-8")
exec(compile(source[:source.index("taps, asked = [], store.asked")], "needs.py", "exec"))
from PIL import Image

bad = []
exe = home / "SZ Chat.exe"


def must(what, good):
    print("RESULT", what, good, flush=True)
    if not good:
        bad.append(what)
        shot(f"bad-{len(bad)}")


def names():
    return [p.element_info.name or "" for p in parts() if p.is_visible()]


def until(check, seconds):
    start = time.monotonic()
    while time.monotonic() - start < seconds:
        if check():
            return max(round(time.monotonic() - start, 1), 0.1)
        time.sleep(0.3)
    return None


def handle(action):
    if action.kind == "message":
        app.finish(action, "sent")


def digest():
    return hashlib.sha256(exe.read_bytes()).hexdigest()[:12]


threading.Thread(target=app.serve, args=(handle,), daemon=True).start()
screen.chat("Weekend 周末")
click("composer")
screen.typed("written in 84")
keyboard.send_keys("{ENTER}")
must("sent in 84:", until(lambda: any("written in 84" in n for n in names()), 20))
time.sleep(4)
click("composer")
screen.typed("half a thought")
time.sleep(2)
shot("in-84")
before = digest()
print("RESULT installer over the running 84:", subprocess.run([str(new), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/UPDATE=1"], timeout=300).returncode, before, "->", digest(), flush=True)
must("another program now:", digest() != before)
must("the window comes back by itself after:", until(lambda: bool(screen.windows()), 30))
if not screen.windows():
    subprocess.Popen([str(exe)], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
screen.window(60)
time.sleep(12)
shot("in-87")
screen.chat("Weekend 周末")
must("the chat with its messages:", until(lambda: any("written in 84" in n for n in names()) and any("Hello" in n for n in names()), 40))


def written():
    found = []
    for w in parts():
        if (w.element_info.automation_id or "").split(".")[-1] == "composer":
            for how in (lambda: w.iface_value.CurrentValue, lambda: w.iface_text.DocumentRange.GetText(-1), w.window_text):
                try:
                    found.append(how())
                except Exception:
                    continue
    return found


print("RESULT in the field:", written(), flush=True)
must("the unsent words:", any("half a thought" in t for t in written()))
app.publish("room", "2", thread="Weekend 周末", sender="Mei", sender_id="mei", group=True, can_reply=True, text="Hello 87",
            message_timestamp_ms=int(time.time() * 1000))
must("a new message comes in after:", until(lambda: any("Hello 87" in n for n in names()), 60))
app.link("down")
must("and what is new works, after:", until(lambda: "Waiting for connection…" in names(), 130))
shot("waiting")
print("RESULT", "all steps done" if not bad else "FAILED: " + " ".join(bad), flush=True)
running.close()
os._exit(1 if bad else 0)
