"""One's own pictures as stickers: a photo with a phone's colors and notes, a large moving picture, the file dialog, and quitting meanwhile.

maker.py <new installer> <helper> <folder>"""

import pathlib
import struct
import sys

only_quit = "quit" in sys.argv
source = pathlib.Path(__file__).with_name("needs.py").read_text(encoding="utf-8")
exec(compile(source[:source.index("taps, asked = [], store.asked")], "needs.py", "exec"))
import io
import dataclasses
import ctypes
from PIL import Image, ImageCms, ImageDraw
from pywinauto import Desktop, mouse
from connector import Media

bad = []
base = pathlib.Path(os.environ["LOCALAPPDATA"])


def say(*words):
    print(f"RESULT [{time.monotonic() - began:5.1f}]", *words, flush=True)


def must(what, good):
    say(what, good)
    if not good:
        bad.append(what)
        shot(f"bad-{len(bad)}")


def until(check, seconds, pause=0.2):
    start = time.monotonic()
    while time.monotonic() - start < seconds:
        if check():
            return max(round(time.monotonic() - start, 1), 0.1)
        time.sleep(pause)
    return None


def everywhere():
    own = screen.window().element_info.process_id
    return [part for top in Desktop(backend="uia").windows(process=own) for part in [top, *top.descendants()]]


def there(name):
    return [w for w in everywhere() if (w.element_info.automation_id or "").split(".")[-1] == name and w.is_visible()]


def told(words):
    return [w.element_info.name for w in everywhere() if words in (w.element_info.name or "") and w.is_visible()]


def p3():
    """A profile with the wide colors of a phone's camera, made here."""
    number = lambda value: struct.pack(">i", round(value * 65536))
    xyz = lambda *v: b"XYZ \0\0\0\0" + b"".join(map(number, v))
    text = b"wide\0"
    curve = b"curv\0\0\0\0" + struct.pack(">IH", 1, 0x0233) + b"\0\0"
    parts_ = {b"desc": b"desc\0\0\0\0" + struct.pack(">I", len(text)) + text + b"\0" * 78, b"cprt": b"text\0\0\0\0none\0",
              b"wtpt": xyz(0.9642, 1, 0.82491), b"rXYZ": xyz(0.51512, 0.2412, -0.00105), b"gXYZ": xyz(0.29198, 0.69225, 0.04189),
              b"bXYZ": xyz(0.1571, 0.06657, 0.78407), b"rTRC": curve, b"gTRC": curve, b"bTRC": curve}
    at, table, body = 132 + 12 * len(parts_), b"", b""
    for name, content in parts_.items():
        content += b"\0" * (-len(content) % 4)
        table += name + struct.pack(">II", at + len(body), len(content))
        body += content
    head = struct.pack(">I", at + len(body)) + b"\0\0\0\0" + b"\x02\x10\0\0" + b"mntrRGB XYZ " + b"\0" * 12 + b"acsp" + b"\0" * 28
    head += number(0.9642) + number(1) + number(0.82491) + b"\0" * 48
    return head + struct.pack(">I", len(parts_)) + table + body


def notes():
    exif = Image.Exif()
    exif[0x010E] = "SECRETNOTE"
    exif.get_ifd(0x8825)[1] = "N"
    return exif.tobytes()


def stickers():
    """The files of one's own stickers, the newest last."""
    found = [f for f in base.rglob("*") if f.is_file() and "stickers" in [p.name.lower() for p in f.parents] and "New stickers" not in str(f) and f.suffix.lower() in (".webp", ".png", ".gif", ".jpg", "")]
    return sorted(found, key=lambda f: f.stat().st_mtime)


wide = p3()
RED = (220, 60, 50)
photo = Image.new("RGB", (1600, 1000), RED)
ImageDraw.Draw(photo).ellipse((1100, 200, 1500, 600), fill=(60, 200, 90))
photo.save(work / "photo.jpg", quality=95, icc_profile=wide, exif=notes())
want = ImageCms.profileToProfile(Image.new("RGB", (1, 1), RED), ImageCms.ImageCmsProfile(io.BytesIO(wide)), ImageCms.createProfile("sRGB")).getpixel((0, 0))
say("the photo's red as everybody shows it:", want, "in its own numbers:", RED)


def moving(name, count, size):
    made = [Image.effect_noise(size, 90).convert("P") for _ in range(count)]
    made[0].save(work / name, save_all=True, append_images=made[1:], duration=80, loop=0)
    say(name, (work / name).stat().st_size, "bytes")


moving("large.gif", 24, (500, 500))
slow = []
for turn in range(500):  # Large and long, yet a small file: it takes a while to make it smaller.
    one = Image.new("P", (1600, 1600), 0)
    one.putpalette([20, 40, 90, 240, 200, 40] + [0] * 762)
    ImageDraw.Draw(one).ellipse((turn * 2, turn * 2, turn * 2 + 500, turn * 2 + 500), fill=1)
    one.paste(Image.effect_noise((160, 160), 90).point(lambda v: v > 128), (1400, 40))
    slow.append(one)
slow[0].save(work / "huge.gif", save_all=True, append_images=slow[1:], duration=80, loop=0, optimize=False)
say("huge.gif", (work / "huge.gif").stat().st_size, "bytes")
del slow
frames = [Image.new("RGB", (300, 300), color) for color in ("red", "green", "blue", "gold")]
frames[0].save(work / "noted.webp", save_all=True, append_images=frames[1:], duration=200, loop=0, exif=notes(), xmp=b"<x>SECRETNOTE</x>")
say("notes in the files before:", [b"SECRETNOTE" in (work / n).read_bytes() for n in ("photo.jpg", "noted.webp")])


def handle(action):
    if action.kind == "fetch":
        return app.give(action, pathlib.Path(action.media.ref).read_bytes())


threading.Thread(target=app.serve, args=(handle,), daemon=True).start()
screen.chat("Weekend 周末")


def arrives(name, number):
    """The picture as a message, and the middle of it."""
    app.publish("room", number, thread="Weekend 周末", sender="Mei", sender_id="mei", group=True, can_reply=True, media=Media.of(work / name, "photo"),
                message_timestamp_ms=int(time.time() * 1000))
    time.sleep(8)
    edge = screen.window().element_info.rectangle.left + 360
    seen_ = [w for w in parts() if w.is_visible() and w.element_info.rectangle.left > edge and ("hoto" in (w.element_info.name or "") or "GIF" in (w.element_info.name or ""))
             and w.element_info.rectangle.width() > 100 and w.element_info.rectangle.height() > 60]
    say("message:", [(w.element_info.name, str(w.element_info.rectangle)) for w in seen_])
    box = seen_[-1].element_info.rectangle
    return (box.left + box.right) // 2, (max(box.top, 100) + min(box.bottom, 640)) // 2


def red(what, box):
    """The photo's red as it is on the screen: of the picture's left edge, where nothing else is."""
    from PIL import ImageGrab
    now_ = ImageGrab.grab().convert("RGB").getpixel(((box.left * 9 + box.right) // 10, (box.top + box.bottom) // 2))
    say(what, now_, "wanted:", want)
    must(what + " not pale:", all(abs(a - b) <= 8 for a, b in zip(now_, want)))


def make_from(place):
    mouse.click("right", place)
    time.sleep(1)
    say("menu:", [w.element_info.name for w in everywhere() if w.element_info.control_type == "MenuItem" and w.is_visible()])
    shot("menu")
    click(text="Add to stickers", kind="MenuItem")


if not only_quit:
    # A photo
    place = arrives("photo.jpg", "p1")
    red("in the chat", [w for w in parts() if w.is_visible() and "Picture photo.jpg" in (w.element_info.name or "")][-1].element_info.rectangle)
    make_from(place)
    must("page to cut it after:", until(lambda: there("addCut"), 20))
    time.sleep(1)
    shot("cut")
    there("cutSquare")[0].click_input()
    time.sleep(0.5)
    shot("cut-square")
    # Only the middle is bright now.
    from PIL import ImageGrab
    box = there("stickerCut")[0].element_info.rectangle
    seen_red = ImageGrab.grab().convert("RGB").getpixel(((box.left + box.right) // 2, (box.top + box.bottom) // 2))
    must(f"where it is cut {seen_red} not pale:", all(abs(a - b) <= 8 for a, b in zip(seen_red, want)))
    there("addCut")[0].click_input()
    must("photo added after:", until(lambda: told("Added to your stickers"), 20))
    shot("photo-added")
    time.sleep(1)
    kept = stickers()
    say("files:", [(str(f.relative_to(base)), f.stat().st_size) for f in kept][-6:])
    first = Image.open(kept[-1])
    color = first.convert("RGB").getpixel((5, 5))
    say("sticker:", first.format, first.size, "red:", color, "wanted:", want, "profile:", bool(first.info.get("icc_profile")))
    must("square, small enough:", first.size[0] == first.size[1] <= 512)
    must("not paler than the photo:", all(abs(a - b) <= 8 for a, b in zip(color, want)))
    must("without the notes:", b"SECRETNOTE" not in kept[-1].read_bytes())
    time.sleep(5)

    # A moving one above 2 MB
    make_from(arrives("large.gif", "p2"))
    say("says that it is made after:", until(lambda: there("makingSticker") or told("Making the sticker"), 10))
    shot("making")
    must("large one added after:", until(lambda: told("Added to your stickers"), 180))
    time.sleep(1)
    kept = stickers()
    second = Image.open(kept[-1])
    say("sticker:", second.format, second.size, "pictures:", getattr(second, "n_frames", 1), "bytes:", kept[-1].stat().st_size)
    must("it moves and fits:", second.format == "WEBP" and second.n_frames > 1 and kept[-1].stat().st_size <= 2_000_000)
    time.sleep(5)


def choose(name):
    if not there("newSticker"):
        click("stickers")
        until(lambda: there("newSticker"), 10)
    shot("panel")
    there("newSticker")[0].click_input()
    must("file dialog after:", until(lambda: told("Choose pictures"), 20))
    time.sleep(1.5)
    shot("dialog")
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value $env:CLIP"], env=dict(os.environ, CLIP=str(work / name)), check=True)
    keyboard.send_keys("^v")
    time.sleep(0.5)
    keyboard.send_keys("{ENTER}")


if not only_quit:
    # From the file dialog
    count = len(stickers())
    choose("noted.webp")
    must("chosen one added after:", until(lambda: len(stickers()) > count, 20))
    time.sleep(2)
    shot("panel-after")
    third = stickers()[-1]
    say("sticker:", Image.open(third).format, Image.open(third).size, "pictures:", Image.open(third).n_frames)
    must("moving one without the notes:", b"SECRETNOTE" not in third.read_bytes() and Image.open(third).n_frames == 4)

# Quitting meanwhile
choose("huge.gif")
must("is being made after:", until(lambda: there("makingSticker") or told("Making the sticker"), 20))
time.sleep(1)
must("still being made:", bool(there("makingSticker") or told("Making the sticker")))
shot("making-huge")
kernel = ctypes.WinDLL("kernel32")
kernel.OpenProcess.restype = ctypes.c_void_p
app_ = ctypes.c_void_p(kernel.OpenProcess(0x100000, False, screen.window().element_info.process_id))
start = time.monotonic()
subprocess.run([str(home / "SZ Chat.exe"), "--quit"], timeout=60)
assert app_.value and kernel.WaitForSingleObject(app_, 90000) in (0, 0x102)
took = round(time.monotonic() - start, 1)
say("ended after", took, "s")
must("quitting doesn't wait for it:", took < 8)
subprocess.Popen([str(home / "SZ Chat.exe")], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
screen.window(60)
time.sleep(6)
say("left over:", [str(f.name) for f in base.rglob("New stickers/*")])
shot("again")
say("all steps done" if not bad else "FAILED:", *bad)
running.close()
os._exit(1 if bad else 0)
