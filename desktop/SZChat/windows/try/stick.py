"""One's own stickers: kept from a chat of a linked app, sent, removed. WebP, still and moving, and GIF.

stick.py <new installer> <helper> <folder> [<a newer installer>]"""

import dataclasses
import os
import sys
import pathlib

given = list(sys.argv)
source = pathlib.Path(__file__).with_name("needs.py").read_text(encoding="utf-8")
exec(compile(source[:source.index("taps, asked = [], store.asked")], "needs.py", "exec"))
from connector import Media
from PIL import Image, ImageDraw
from pywinauto import mouse
from screen import parts

failed = []


def say(*words):
    print(f"RESULT [{time.monotonic() - began:5.1f}]", *words, flush=True)


def names():
    return [w.element_info.name or "" for w in parts() if w.is_visible()]


def step(what):
    def run(work):
        try:
            work()
        except Exception:
            import traceback
            failed.append(what)
            print("FAILED", what, flush=True)
            traceback.print_exc()
            shot("failed")
    return run


def frames(color, count):
    made = []
    for number in range(count):
        frame = Image.new("RGBA", (320, 320), (0, 0, 0, 0))
        ImageDraw.Draw(frame).ellipse((20 + number * 22, 60, 160 + number * 22, 200), fill=color)
        made.append(frame)
    return made


def everywhere():
    """The panel is a window of its own."""
    from pywinauto import Desktop
    own = screen.window().element_info.process_id
    return [part for top in Desktop(backend="uia").windows(process=own) for part in [top, *top.descendants()]]


def there(name):
    return [w for w in everywhere() if (w.element_info.automation_id or "").split(".")[-1].startswith(name) and w.is_visible()]


got = []


def handle(action):
    if action.kind == "fetch":
        return app.give(action, pathlib.Path(action.media.ref).read_bytes())
    got.append((action.kind, action.text, action.media and (action.media.kind, action.media.name, action.media.sticker)))
    if action.kind == "message":
        app.finish(action, "sent", message_id="own-" + action.reply_id)


def cards():
    return [w for w in parts() if w.is_visible() and "icker" in (w.element_info.name or "") and w.element_info.rectangle.width() > 60 and w.element_info.rectangle.left > screen.window().element_info.rectangle.left + 360]


def moves(box):
    """Whether something on the screen moves there."""
    from PIL import ImageGrab, ImageChops
    one = ImageGrab.grab(box)
    for _ in range(12):
        time.sleep(0.15)
        if ImageChops.difference(one.convert("RGB"), ImageGrab.grab(box).convert("RGB")).getbbox():
            return True
    return False


def media(file):
    """Windows doesn't know what a .webp is, so it is said here."""
    return dataclasses.replace(Media.of(file, "photo", sticker=True), mime=f"image/{file.suffix[1:]}")


@step("stickers in a chat")
def _():
    app.thread("room", title="Weekend 周末", group=True, can_reply=True, features=("photo", "quote", "react"))
    threading.Thread(target=app.serve, args=(handle,), daemon=True).start()
    still, moving, gif = work / "still.webp", work / "moving.webp", work / "ball.gif"
    frames("red", 1)[0].save(still, lossless=True)
    first, *rest = frames("green", 7)
    first.save(moving, save_all=True, append_images=rest, duration=120, loop=0, lossless=True)
    first, *rest = [f.convert("RGB") for f in frames("orange", 7)]
    first.save(gif, save_all=True, append_images=rest, duration=120, loop=0)
    for number, file in enumerate((still, moving, gif)):
        app.publish("room", f"s{number}", thread="Weekend 周末", sender="Mei", sender_id="mei", group=True, can_reply=True, media=media(file),
                    message_timestamp_ms=int(time.time() * 1000))
    screen.chat("Weekend 周末")
    time.sleep(12)
    shot("stickers")
    time.sleep(0.4)
    shot("stickers-later")
    say("in the chat:", [(w.element_info.control_type, w.element_info.name, str(w.element_info.rectangle)) for w in cards()])


def shapes():
    return sorted({(w.element_info.rectangle.left, w.element_info.rectangle.top, w.element_info.rectangle.right, w.element_info.rectangle.bottom) for w in cards() if w.element_info.rectangle.width() == 160})


@step("kept")
def _():
    say("moving:", [(s, moves(s)) for s in shapes()])
    for place in range(3):
        left, top, right, bottom = shapes()[-3:][place]
        if bottom > screen.window().element_info.rectangle.bottom - 90:
            mouse.scroll((left + 80, 400), -10)
            time.sleep(1.5)
            left, top, right, bottom = shapes()[-1]
        mouse.click("right", (left + 40, (top + bottom) // 2))
        time.sleep(1)
        say("menu:", [w.element_info.name for w in parts(control_type="MenuItem") if w.is_visible()])
        if not place:
            shot("menu")
        click(text="Add to my stickers", kind="MenuItem")
        time.sleep(4)
        say("told:", [n for n in names() if "your stickers" in n])


@step("the panel")
def _():
    click("stickers")
    time.sleep(2)
    shot("panel")
    kept = there("sticker-")
    say("panel:", [w.element_info.name for w in kept], [w.element_info.name for w in everywhere() if w.element_info.name in ("Recent", "My stickers")])
    r = [w.element_info.rectangle for w in kept]
    say("moving in it:", [moves((a.left, a.top, a.right, a.bottom)) for a in r])
    kept[0].click_input()
    time.sleep(4)
    there("sticker-")[0].click_input()
    time.sleep(5)
    say("the app got:", got)
    shot("sent")
    kept = there("sticker-")
    say("panel still open:", len(kept), [w.element_info.name for w in everywhere() if w.element_info.name in ("Recent", "My stickers")])
    kept[1].click_input(button="right")
    time.sleep(1.5)
    shot("panel-menu")
    items = [w for w in everywhere() if w.element_info.control_type == "MenuItem" and w.is_visible()]
    say("menu:", [w.element_info.name for w in items])
    next(w for w in items if w.element_info.name == "Remove").click_input()
    time.sleep(1.5)
    say("removed:", len(there("sticker-")), [w.element_info.name for w in everywhere() if "Removed from" in (w.element_info.name or "") or w.element_info.name == "Undo"])
    undo = [w for w in everywhere() if w.element_info.name == "Undo" and w.is_visible()]
    if undo:
        undo[-1].click_input()
    time.sleep(1.5)
    if not there("sticker-"):
        click("stickers")
        time.sleep(2)
    say("back:", len(there("sticker-")))
    shot("undone")


@step("after the update a removed sticker keeps its picture")
def _():
    import subprocess
    if len(given) < 5:
        return
    home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat" / "SZ Chat.exe"

    def again():
        subprocess.run([str(home), "--quit"], timeout=30)
        time.sleep(4)
        subprocess.Popen([str(home)], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        screen.window(60)
        time.sleep(5)
        click(text="Example Chat")
        time.sleep(1)
        screen.chat("Weekend 周末")
        time.sleep(4)

    keyboard.send_keys("{ESC}")
    subprocess.run([str(home), "--quit"], timeout=30)
    time.sleep(4)
    print("installed", subprocess.run([str(pathlib.Path(given[4]).resolve()), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"], timeout=300).returncode, flush=True)
    time.sleep(3)
    again()
    shot("updated")
    say("moving after the update:", [(q, moves(q)) for q in shapes()])
    click("stickers")
    time.sleep(3)
    shot("panel-after-restart")
    for _ in range(3):
        kept = there("sticker-")
        if not kept:
            break
        kept[-1].click_input(button="right")
        time.sleep(1)
        next(w for w in everywhere() if w.element_info.control_type == "MenuItem" and w.element_info.name == "Remove").click_input()
        time.sleep(1.5)
    say("left in the panel:", len(there("sticker-")))
    keyboard.send_keys("{ESC}")
    again()
    again()
    shot("after-two-starts")
    say("in the chat:", [(w.element_info.name, str(w.element_info.rectangle)) for w in cards()])


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
