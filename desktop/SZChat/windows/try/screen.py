"""The SZ Chat window as a person uses it: found through Windows' accessibility tree, driven with mouse and keyboard."""

import pathlib
import time

from PIL import ImageGrab
from pywinauto import Desktop, keyboard, mouse

OUT = pathlib.Path("shots")
OUT.mkdir(exist_ok=True)
count = 0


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


def tree(limit=200):
    lines = []
    for item in window().descendants()[:limit]:
        info = item.element_info
        name, text = (info.automation_id or "").split(".")[-1], (info.name or "")[:80]
        lines.append(f"{info.control_type:12} {name:28} {text!r} {info.rectangle}")
    return "\n".join(lines)


def find(name=None, text=None, seconds=20, kind=None):
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        for item in window().descendants():
            info = item.element_info
            if name and (info.automation_id or "").split(".")[-1] != name:
                continue
            if text and text not in (info.name or ""):
                continue
            if kind and info.control_type != kind:
                continue
            if item.is_visible() and info.rectangle.width() > 0:
                return item
        time.sleep(0.3)
    shot(f"missing-{name or 'text'}")
    print(tree())
    raise TimeoutError(name or text)


def click(name=None, text=None, seconds=20, kind=None, button="left"):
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
        rows = [w for w in window().descendants() if name in (w.element_info.name or "") and w.is_visible()]
        rows = [r.element_info.rectangle for r in rows if 0 < r.element_info.rectangle.left - edge < 200]
        if rows:
            mouse.click("left", (rows[0].left + 20, (rows[0].top + rows[0].bottom) // 2))
            time.sleep(1)
            return
        time.sleep(0.3)
    raise TimeoutError(name)


def typed(text):
    keyboard.send_keys(text, with_spaces=True, pause=0.02)
