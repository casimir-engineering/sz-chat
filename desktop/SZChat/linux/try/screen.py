"""The SZ Chat window as a person uses it: found through the accessibility tree, driven with mouse and keyboard."""

import os
import pathlib
import subprocess
import time

import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi  # noqa: E402

OUT = pathlib.Path(os.environ.get("SHOTS", "shots"))
OUT.mkdir(exist_ok=True)
count = 0


def say(*words):
    print("RESULT", *words, flush=True)


def run(*command, **more):
    return subprocess.run(command, capture_output=True, text=True, **more)


def shot(name):
    global count
    count += 1
    run("import", "-window", "root", str(OUT / f"{count:02}-{name}.png"))


def app():
    desk = Atspi.get_desktop(0)
    for i in range(desk.get_child_count()):
        one = desk.get_child_at_index(i)
        if one and (one.get_name() or "") == "SZ Chat":
            one.clear_cache()
            return one


def walk(item, depth=0):
    if item is None or depth > 40:
        return
    try:
        yield item
        for i in range(min(item.get_child_count(), 400)):
            yield from walk(item.get_child_at_index(i), depth + 1)
    except Exception:
        return


class Part:
    def __init__(self, item):
        self.item = item
        self.name = item.get_name() or ""
        self.id = (item.get_accessible_id() or "").split(".")[-1]
        self.role = item.get_role_name()
        states = item.get_state_set()
        self.shown = states.contains(Atspi.StateType.SHOWING) and states.contains(Atspi.StateType.VISIBLE)
        self.on = states.contains(Atspi.StateType.ENABLED)
        try:
            box = item.get_extents(Atspi.CoordType.SCREEN)
            self.box = (box.x, box.y, box.width, box.height)
        except Exception:
            self.box = (0, 0, 0, 0)

    def __str__(self):
        return f"{self.role:14} {self.id:26} {self.name[:80]!r} {self.box} {'' if self.on else 'off'}"


def parts():
    found = []
    for item in walk(app()):
        try:
            part = Part(item)
        except Exception:
            continue
        if part.shown and part.box[2] > 0:
            found.append(part)
    return found


def tree():
    return "\n".join(map(str, parts()))


def find(id=None, text=None, role=None, seconds=20, must=True):
    until = time.monotonic() + seconds
    while True:
        for part in parts():
            if (not id or part.id == id) and (not text or text in part.name) and (not role or role in part.role):
                return part
        if time.monotonic() > until:
            if not must:
                return None
            shot(f"missing-{id or 'text'}")
            print(tree(), flush=True)
            raise TimeoutError(id or text)
        time.sleep(0.3)


def click(id=None, text=None, role=None, seconds=20, button=1):
    part = find(id, text, role, seconds)
    x, y, w, h = part.box
    run("xdotool", "mousemove", str(x + w // 2), str(y + h // 2), "click", str(button))
    time.sleep(0.5)
    return part


def keys(*names):
    run("xdotool", "key", "--clearmodifiers", *names)
    time.sleep(0.4)


def clip(data, kind="UTF8_STRING"):
    """xclip stays until something else is copied."""
    subprocess.run(["xclip", "-selection", "clipboard", "-t", kind], input=data if isinstance(data, bytes) else data.encode(),
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
    time.sleep(0.3)


def paste(text):
    clip(text)
    keys("ctrl+v")


def chat(name, seconds=60):
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        for part in parts():
            if name in part.name and part.box[0] < 330 and part.box[3] < 120 and part.box[1] > 60:
                x, y, w, h = part.box
                run("xdotool", "mousemove", str(x + min(w, 200) // 2), str(y + h // 2), "click", "1")
                time.sleep(1)
                return
        time.sleep(0.4)
    shot("no-chat")
    print(tree(), flush=True)
    raise TimeoutError(name)


class Program:
    """SZ Chat itself, as its own process."""
    def __init__(self, path, *more):
        self.log = open(OUT / "app.log", "ab")
        self.process = subprocess.Popen([str(path), *more], stdin=subprocess.DEVNULL, stdout=self.log, stderr=self.log)

    def stop(self, path):
        subprocess.run([str(path), "--quit"], timeout=30)
        self.process.wait(20)
