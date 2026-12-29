"""The published 98 with a linked chat in it, and the new version over it: what was there is still there.

from98.py <new installer> <helper> <folder>"""

import hashlib
import pathlib
import subprocess
import sys
import urllib.request

given = list(sys.argv)
over = pathlib.Path(given[1]).resolve()  # linked.py has a "new" of its own
old = pathlib.Path("98.exe").resolve()
urllib.request.urlretrieve("https://github.com/casimir-engineering/sz-chat/releases/download/v0.5.0-preview.301/SZChat-windows-x64.exe", old)
assert hashlib.sha256(old.read_bytes()).hexdigest() == "4e1944b76d26544888fec31d4feddd3dfe488d8334ca86d083c5d4961a587f71"
sys.argv[1] = str(old)
source = pathlib.Path(__file__).with_name("needs.py").read_text(encoding="utf-8")
exec(compile(source[:source.index("taps, asked = [], store.asked")], "needs.py", "exec"))
from PIL import Image

bad, got = [], []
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
        got.append(action.text)
        app.finish(action, "sent")


def digest():
    return hashlib.sha256(exe.read_bytes()).hexdigest()[:12]


threading.Thread(target=app.serve, args=(handle,), daemon=True).start()
screen.chat("Weekend 周末")
click("composer")
screen.typed("written in 98")
keyboard.send_keys("{ENTER}")
must("sent in 98:", until(lambda: any("written in 98" in n for n in names()), 20))
time.sleep(4)
click("composer")
screen.typed("half a thought")
time.sleep(2)
shot("in-98")
before = digest()
# As the app does it: it starts the installer and goes; the installer waits for that.
setup = subprocess.Popen([str(over), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/UPDATE=1"])
subprocess.run([str(exe), "--quit"], timeout=60)
print("RESULT installer over 98:", setup.wait(timeout=300), before, "->", digest(), flush=True)
must("another program now:", digest() != before)
must("the window comes back by itself after:", until(lambda: bool(screen.windows()), 30))
if not screen.windows():
    subprocess.Popen([str(exe)], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
screen.window(60)
time.sleep(12)
shot("in-99")
# It opens with one's own chats; those of the linked app have a tab.
tab = [p.element_info.rectangle for p in parts() if p.is_visible() and (p.element_info.name or "").startswith("Example Chat")][0]
screen.mouse.click("left", ((tab.left + tab.right) // 2, (tab.top + tab.bottom) // 2))
time.sleep(1)
shot("tab")
screen.chat("Weekend 周末")
must("the chat with its messages:", until(lambda: any("written in 98" in n for n in names()) and any("Hello" in n for n in names()), 40))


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
app.publish("room", "2", thread="Weekend 周末", sender="Mei", sender_id="mei", group=True, can_reply=True, text="Hello 99",
            message_timestamp_ms=int(time.time() * 1000))
must("a new message comes in after:", until(lambda: any("Hello 99" in n for n in names()), 60))
click("composer")
keyboard.send_keys("^a")
screen.typed("written after")
keyboard.send_keys("{ENTER}")
must("the app gets a new text after:", until(lambda: "written after" in got, 60))
shot("after")


# Codes and links: from another app, in a message, pasted, and beside a picture about to be sent.
import winreg
import io
import win32clipboard

LINK = "szchat://connect?v=1&id=brave-otter&source=other.chat&name=Other%20Example&code=" + "ab" * 16 + "&key=" + "K" * 43
with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\Classes\szchat\shell\open\command") as key:
    print("RESULT opens links with:", winreg.QueryValue(key, None), flush=True)


def asks(what, words, no="Cancel"):
    must(what, until(lambda: any(words in n for n in names()), 20))
    shot(what.split()[0])
    keyboard.send_keys("{ESC}")
    time.sleep(1)


# As a browser does it.
import os
os.startfile(LINK)
asks("outside: the question:", "Connect Other Example?")
app.publish("room", "9", thread="Weekend 周末", sender="Mei", sender_id="mei", group=True, can_reply=True,
            text="See example.com/map or noreply@example.com", message_timestamp_ms=int(time.time() * 1000))
time.sleep(3)
shot("links")


def copy_code(words):
    import qrcode
    made = io.BytesIO()
    qrcode.make(words).convert("RGB").save(made, "BMP")
    win32clipboard.OpenClipboard()
    win32clipboard.EmptyClipboard()
    win32clipboard.SetClipboardData(win32clipboard.CF_DIB, made.getvalue()[14:])
    win32clipboard.CloseClipboard()


copy_code(LINK)
click("composer")
keyboard.send_keys("^v")
must("beside the picture:", until(lambda: any(n == "Use code" for n in names()), 20))
shot("beside")
click("useFoundCode")
asks("used: the question:", "Connect Other Example?")
click("clearFiles")
click("search")
keyboard.send_keys("^v")
asks("pasted into search: the question:", "Connect Other Example?")
click("scan")
must("the scan window:", until(lambda: any(n == "Capture from screen" for n in names()), 20))
shot("scan")
click("scanCapture")
time.sleep(4)
shot("capture")
print("RESULT after capture:", [n for n in names() if "Shift" in n or "Capture" in n], flush=True)
print("RESULT", "all steps done" if not bad else "FAILED: " + " ".join(bad), flush=True)
running.close()
os._exit(1 if bad else 0)
