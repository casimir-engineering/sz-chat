"""The published 96 with a linked chat in it, and the new version over it: what was there is still there.
Then one search in Settings and one address in a message.

from96.py <new installer> <helper> <folder>"""

import hashlib
import pathlib
import subprocess
import sys
import urllib.request

given = list(sys.argv)
over = pathlib.Path(given[1]).resolve()  # linked.py has a "new" of its own
old = pathlib.Path("96.exe").resolve()
urllib.request.urlretrieve("https://github.com/casimir-engineering/sz-chat/releases/download/v0.5.0-preview.290/SZChat-windows-x64.exe", old)
assert hashlib.sha256(old.read_bytes()).hexdigest() == "3f27be1dc1eb8397a1f4bf4e1b53d08c2b4cf1991739fa7d7cb8701fd89324d8"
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
screen.typed("written in 96")
keyboard.send_keys("{ENTER}")
must("sent in 96:", until(lambda: any("written in 96" in n for n in names()), 20))
time.sleep(4)
click("composer")
screen.typed("half a thought")
time.sleep(2)
shot("in-96")
before = digest()
# As the app does it: it starts the installer and goes; the installer waits for that.
setup = subprocess.Popen([str(over), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/UPDATE=1"])
subprocess.run([str(exe), "--quit"], timeout=60)
print("RESULT installer over 96:", setup.wait(timeout=300), before, "->", digest(), flush=True)
must("another program now:", digest() != before)
must("the window comes back by itself after:", until(lambda: bool(screen.windows()), 30))
if not screen.windows():
    subprocess.Popen([str(exe)], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
screen.window(60)
time.sleep(12)
shot("in-97")
# It opens with one's own chats; those of the linked app have a tab.
tab = [p.element_info.rectangle for p in parts() if p.is_visible() and (p.element_info.name or "").startswith("Example Chat")][0]
screen.mouse.click("left", ((tab.left + tab.right) // 2, (tab.top + tab.bottom) // 2))
time.sleep(1)
shot("tab")
screen.chat("Weekend 周末")
must("the chat with its messages:", until(lambda: any("written in 96" in n for n in names()) and any("Hello" in n for n in names()), 40))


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
app.publish("room", "2", thread="Weekend 周末", sender="Mei", sender_id="mei", group=True, can_reply=True, text="Hello 97",
            message_timestamp_ms=int(time.time() * 1000))
must("a new message comes in after:", until(lambda: any("Hello 97" in n for n in names()), 60))
click("composer")
keyboard.send_keys("^a")
screen.typed("written after")
keyboard.send_keys("{ENTER}")
must("the app gets a new text after:", until(lambda: "written after" in got, 60))
shot("after")
def power(line):
    return subprocess.run(["powershell", "-NoProfile", "-Command", line], capture_output=True, text=True, encoding="utf-8").stdout.strip()


ADDRESS = "1600 Pennsylvania Avenue NW, Washington, DC 20500"
app.publish("room", "3", thread="Weekend 周末", sender="Mei", sender_id="mei", group=True, can_reply=True, text=ADDRESS,
            message_timestamp_ms=int(time.time() * 1000))
until(lambda: any(ADDRESS == n for n in names()), 60)
time.sleep(1)
shot("address")
words = [p.element_info.rectangle for p in parts() if p.is_visible() and p.element_info.name == ADDRESS][-1]
spot = (words.left + 40, words.top + 10)
screen.mouse.click("right", spot)
time.sleep(1)
shot("address-menu")
keyboard.send_keys("{DOWN}{DOWN}{ENTER}")
time.sleep(1)
copied = power("[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-Clipboard")
print("RESULT copied:", copied, flush=True)
must("the address is copied:", copied == ADDRESS)
LINES = "(Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -match 'bing[.]com/maps' }).CommandLine"
must("no map before the click:", not power(LINES))
screen.mouse.click("left", spot)
opened = []
must("the map opens after:", until(lambda: opened.append(power(LINES)) or opened[-1], 40))
print("RESULT opened:", opened[-1][-200:], flush=True)
time.sleep(3)
shot("map")
power("Get-Process msedge -ErrorAction SilentlyContinue | Stop-Process -Force")
time.sleep(2)
screen.window().set_focus()
screen.press("menu")
time.sleep(1)
screen.press("menuSettings")
time.sleep(1.5)
shot("settings")
screen.typed("startup")
time.sleep(1)
shot("found")
keyboard.send_keys("{ENTER}")
time.sleep(0.6)
shot("marked")
must("the page of what was found:", screen.seen("startWithWindows"))
keyboard.send_keys("{ESC}")
time.sleep(1.5)
shot("back")
must("back at the results:", screen.seen("settingsSearch") and screen.seen("settingsFound"))
keyboard.send_keys("^a")
screen.typed("sounds")
time.sleep(1)
keyboard.send_keys("{DOWN}{ENTER}")
time.sleep(0.6)
shot("sounds")
must("another page:", screen.seen("alertSound"))
print("RESULT", "all steps done" if not bad else "FAILED: " + " ".join(bad), flush=True)
running.close()
os._exit(1 if bad else 0)
