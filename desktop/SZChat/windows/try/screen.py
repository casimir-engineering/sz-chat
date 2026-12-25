"""The SZ Chat window as a person uses it: found through Windows' accessibility tree, driven with mouse and keyboard."""

import base64
import io
import pathlib
import subprocess
import time

from _ctypes import COMError

from PIL import Image, ImageDraw, ImageGrab
from pywinauto import Desktop, keyboard, mouse

OUT = pathlib.Path("shots")
OUT.mkdir(exist_ok=True)
count = 0
PAGE = []  # Not empty: a script that wants the page of folders itself.


def shot(name):
    global count
    count += 1
    ImageGrab.grab(all_screens=True).save(OUT / f"{count:02}-{name}.png")


def windows():
    return [w for w in Desktop(backend="uia").windows() if "SZ Chat" in w.window_text() and "Setup" not in w.window_text()]


def window(seconds=40):
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        for found in windows():
            if found.element_info.class_name.startswith("ChatWindow") or found.element_info.control_type == "Window":
                return found
        time.sleep(0.3)
    raise TimeoutError("window")


def parts(**wanted):
    """What is in the window. Windows sometimes drops such a question while the window changes: then it is asked again."""
    for _ in range(4):
        try:
            return window().descendants(**wanted)
        except (COMError, KeyError):
            time.sleep(0.5)
    return window().descendants(**wanted)


def tree(limit=200):
    lines = []
    for item in parts()[:limit]:
        info = item.element_info
        try:
            name, text = (info.automation_id or "").split(".")[-1], (info.name or "")[:80]
            lines.append(f"{info.control_type or 'gone':12} {name:28} {text!r} {info.rectangle}")
        except COMError:
            continue  # It left the window meanwhile.
    return "\n".join(lines)


def find(name=None, text=None, seconds=20, kind=None):
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        for item in parts():
            info = item.element_info
            try:
                if name and (info.automation_id or "").split(".")[-1] != name:
                    continue
                if text and text not in (info.name or ""):
                    continue
                if kind and info.control_type != kind:
                    continue
                if item.is_visible() and info.rectangle.width() > 0:
                    return item
            except COMError:
                continue
        time.sleep(0.3)
    shot(f"missing-{name or 'text'}")
    print(tree())
    raise TimeoutError(name or text)


def seen(name):
    return any((w.element_info.automation_id or "").split(".")[-1] == name and w.is_visible() for w in parts())


def click(name=None, text=None, seconds=20, kind=None, button="left"):
    """From 52 on, the three lines open a menu: "menu" goes on to the profile, and "newGroup" is in there."""
    if name == "newGroup" and not seen(name):
        press("menu")
        time.sleep(0.6)
    item = press(name, text, seconds, kind, button)
    if name == "manageFolders":  # From 73 on this is a page with all folders.
        time.sleep(0.8)
        if not seen("folderName") and seen("newFolder") and not PAGE:
            press("newFolder")
            time.sleep(0.6)
    if name == "menu":
        time.sleep(0.6)
        if seen("menuProfile"):
            press("menuProfile")
            time.sleep(0.6)
    return item


def press(name=None, text=None, seconds=20, kind=None, button="left"):
    item = find(name, text, seconds, kind)
    box = item.element_info.rectangle
    mouse.click(button, ((box.left + box.right) // 2, (box.top + box.bottom) // 2))
    time.sleep(0.4)
    return item


def chat(name, seconds=60):
    """Opens a chat from the list. An open chat has the same name above it, farther right."""
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        edge = window().element_info.rectangle.left
        rows = [w for w in parts() if name in (w.element_info.name or "") and w.is_visible()]
        rows = [r.element_info.rectangle for r in rows if 0 < r.element_info.rectangle.left - edge < 200]
        if rows:
            mouse.click("left", (rows[0].left + 100, (rows[0].top + rows[0].bottom) // 2))
            time.sleep(1)
            return
        time.sleep(0.3)
    raise TimeoutError(name)


def typed(text):
    keyboard.send_keys(text, with_spaces=True, pause=0.02)


def photo(dot, ground, wide=256):
    """A dot on a ground, 256 pixels high, as set_picture and change_group take it. What is wider is white at both sides."""
    image = Image.new("RGB", (wide, 256), "white")
    left = (wide - 256) // 2
    ImageDraw.Draw(image).rectangle((left, 0, left + 255, 255), fill=ground)
    ImageDraw.Draw(image).ellipse((left + 56, 56, left + 200, 200), fill=dot)
    return image


def choice(image):
    file = io.BytesIO()
    image.save(file, "JPEG", quality=88)
    return {"kind": "image", "data_base64": base64.b64encode(file.getvalue()).decode()}


def shows(dot, ground, seconds=40):
    """Whether both colors of such a photo are on the screen."""
    until = time.monotonic() + seconds
    while True:
        colors = ImageGrab.grab().convert("RGB").getcolors(1 << 24)
        if all(sum(n for n, c in colors if all(abs(a - b) < 14 for a, b in zip(c, w))) > 60 for w in (dot, ground)):
            return True
        if time.monotonic() > until:
            return False
        time.sleep(1)


def notices():
    """The texts of the notifications that Windows keeps for SZ Chat."""
    script = """[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.UI.Notifications.ToastNotificationManager]::History.GetHistory('Shenzhen.SZChat') | ForEach-Object { $_.Content.InnerText }"""
    done = subprocess.run(["powershell", "-NoProfile", "-Command", script], capture_output=True, text=True)
    return done.stdout.split("\n")[:-1] or done.stderr[:300]


def toast(text, seconds=25):
    """The notification that says so, once it stands still."""
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        for w in Desktop(backend="uia").windows():
            try:
                if w.window_text() != "SZ Chat" and any(text in (c.element_info.name or "") for c in w.descendants()):
                    time.sleep(1.5)
                    return w
            except COMError:
                continue
        time.sleep(0.3)
    raise TimeoutError("no notification: " + text)
