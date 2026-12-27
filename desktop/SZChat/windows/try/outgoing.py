"""Photos in a linked chat: smaller, or whole with "Original"; not sent and sent again; and a deleted one leaves no copy behind.

outgoing.py <new installer> <helper> <folder>"""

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
bridge.open_plain = lambda path, root=None: open(path, "rb")  # The connector's own way is for macOS and Linux.
from pywinauto import mouse
from PIL import ImageGrab
from screen import parts

began, bad, got, failing = time.monotonic(), [], [], []


def say(*what):
    print(f"RESULT [{time.monotonic() - began:5.1f}]", *what, flush=True)


def until(check, seconds):
    start = time.monotonic()
    while time.monotonic() - start < seconds:
        if check():
            return max(round(time.monotonic() - start, 1), 0.1)
        time.sleep(0.3)
    return None


def must(what, good):
    say(what, good)
    if not good:
        bad.append(what)
        shot("bad-" + str(len(bad)))


def copies():
    """The app's own copies of what was sent."""
    base_ = pathlib.Path(os.environ["LOCALAPPDATA"])
    return sorted((str(f.relative_to(f.parents[1])), f.stat().st_size) for f in base_.glob("SZChat/**/Outgoing/*/*") if f.is_file())


def handle(action):
    if action.kind != "message":
        return
    if getattr(action, "media", None):
        file = pathlib.Path(app.save(action, work))
        with Image.open(file) as image:
            got.append((action.media.name, file.stat().st_size, image.size, bool(image.getexif().get_ifd(0x8825)), bool(failing)))
        say("arrived:", got[-1])
    time.sleep(1)
    app.finish(action, "failed" if failing else "sent")


exif = Image.Exif()
exif.get_ifd(0x8825)[1] = "N"
large = Image.effect_mandelbrot((4000, 3000), (-2, -1.2, 1, 1.2), 90).convert("RGB")
large = Image.blend(large, Image.effect_noise((4000, 3000), 60).convert("RGB"), 0.4)
large.save(work / "made-large.jpg", quality=92, exif=exif.tobytes())
size = (work / "made-large.jpg").stat().st_size
say("the photo:", size, "bytes")

app = Connector.open(work / "demo")
app.thread("max", title="Max", can_reply=True, features=("file", "photo"))
app.publish("max", "1", thread="Max", sender="Max", can_reply=True, text="Hello", message_timestamp_ms=int(time.time() * 1000))
threading.Thread(target=app.serve, args=(handle,), daemon=True).start()
screen.chat("Max")
find(text="Hello", seconds=60)


def send(original=False):
    before = len(got)
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -LiteralPath $env:CLIP"], env=dict(os.environ, CLIP=str(work / "made-large.jpg")), check=True)
    click("composer")
    keyboard.send_keys("^v")
    find("originalPhotos")
    if original:
        click("originalPhotos")
    shot("before-sending")
    keyboard.send_keys("{ENTER}") if not screen.seen("send") else click("send")
    must("arrived after:", until(lambda: len(got) > before, 60))
    time.sleep(4)


def picture():
    """The newest picture in the chat."""
    edge = screen.window().element_info.rectangle.left + 360
    there = [w.element_info.rectangle for w in parts() if w.is_visible() and "icture" in (w.element_info.name or "") and w.element_info.rectangle.left > edge
             and w.element_info.rectangle.width() > 60 and w.element_info.rectangle.height() > 60]
    return max(there, key=lambda r: r.bottom) if there else None


send()
shot("smaller")
shown = screen.window().element_info.rectangle, picture()
must("its picture is shown:", bool(shown[1]) and len(set(ImageGrab.grab(all_screens=True).crop((shown[1].left + 20, shown[1].top + 20, shown[1].right - 20, shown[1].bottom - 20)).convert("RGB").getdata())) > 500)
must("smaller, without the place:", got[-1][1] < size * 2 / 3 and max(got[-1][2]) == 2560 and not got[-1][3])
one = copies()
must("one copy " + str(one) + ":", len(one) == 1)
box = picture()
say("picture:", box)
mouse.click("right", ((box.left + box.right) // 2, (box.top + box.bottom) // 2))
time.sleep(1)
click(text="Delete…", kind="MenuItem")
time.sleep(1)
[p for w in screen.windows() for p in w.descendants(control_type="Button") if p.element_info.name == "Delete" and p.is_visible()][-1].click_input()
must("its copy gone after:", until(lambda: not copies(), 20))
must("the original stays:", (work / "made-large.jpg").stat().st_size == size)
shot("deleted")

send(original=True)
must("whole, without the place:", got[-1][2] == (4000, 3000) and abs(got[-1][1] - size) < 100 and not got[-1][3])
failing.append(1)
send()
must("not sent, said under it:", until(lambda: screen.seen("retry_item") or any("Try again" in (p.element_info.name or "") for p in parts()), 20))
must("its picture is still there:", picture())
shot("not-sent")
failing.clear()
before = len(got)
again = find(text="Try again", kind="Button").element_info.rectangle
for _ in range(2):
    mouse.click("left", ((again.left + again.right) // 2, (again.top + again.bottom) // 2))
    time.sleep(0.15)
time.sleep(12)
must("a quick double click sends once:", len(got) == before + 1)
shot("again")
say("copies left:", copies())
say("all steps done" if not bad else "FAILED:", *bad)
running.close()
os._exit(1 if bad else 0)
