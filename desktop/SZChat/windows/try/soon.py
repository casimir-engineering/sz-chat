"""How soon the three words stand on the page after the friend has them, and whether the window stands still meanwhile.

soon.py <new installer> <helper> <folder>"""

import ctypes
import json
import os
import pathlib
import subprocess
import sys

os.environ["PEER_MORE"] = "compare"
sys.argv = [sys.argv[0], sys.argv[1], *sys.argv[1:4]]
# A computer whose language isn't English, set before the app starts for the first time.
subprocess.run(["powershell", "-NoProfile", "-Command", "Set-WinUserLanguageList -LanguageList de-DE,en-US -Force; (Get-WinUserLanguageList).LanguageTag -join ' '"], check=True)
source = pathlib.Path(__file__).with_name("translate.py").read_text(encoding="utf-8")
exec(compile(source[source.index("import os"):source.index('@step("menu")')], "translate.py", "exec"))
import base64
import queue

from PIL import ImageGrab
from pywinauto import Desktop

import qrraw

known = json.loads((pathlib.Path(__file__).parents[4] / "stack/apps/pdf/portable/friends/core-rs/crates/szfriends-core/src/presentation/compare_words.json").read_text(encoding="utf-8"))
page = None


def everywhere():
    own = screen.window().element_info.process_id
    return [part for top in Desktop(backend="uia").windows(process=own) for part in [top, *top.descendants()]]


def named(*names):
    """What is there under these names, on every page of the app: [(name, words)]"""
    found = [((w.element_info.automation_id or "").split(".")[-1], w) for w in everywhere() if w.is_visible()]
    return [(n, w.element_info.name) for n, w in found if any(n.startswith(one) for one in names)]


def push(name):
    next(w for w in everywhere() if w.is_visible() and (w.element_info.automation_id or "").split(".")[-1] == name).click_input()


def bo_page(on):
    global page
    if on:
        page = bo.sub("compare", conversation_id=chat)
    elif page:
        bo.ask("unsubscribe", subscription=page)
        page = None


def bo_waits(states, seconds=25):
    data = bo.wait(page, lambda d: d.get("state") in states, seconds)
    return data["state"], [w["name"] for w in data.get("words") or []], data


def contact():
    screen.chat("Bo Lindgren")
    time.sleep(1)
    click("title")
    time.sleep(2)


def still(seconds):
    """How long the window took to answer, asked again and again: [(when, how long)] where it was over 0.1 s."""
    handle, began, slow = screen.window().handle, time.monotonic(), []
    answer = ctypes.c_ulong()
    while time.monotonic() - began < seconds:
        asked = time.monotonic()
        ctypes.windll.user32.SendMessageTimeoutW(handle, 0, 0, 0, 0, 8000, ctypes.byref(answer))
        if time.monotonic() - asked > 0.1:
            slow.append((round(asked - began, 2), round(time.monotonic() - asked, 2)))
        time.sleep(0.03)
    return slow


def drawn(place, before):
    return ImageGrab.grab(place, all_screens=True).tobytes() != before


class Second(Peer):
    """Another program on the helper of the app itself: it hears what the app hears, at the same time."""

    def __init__(self):
        self.name, self.count, self.views, self.frames, self.alerts, self.more = "second", 0, {}, queue.Queue(), [], ["compare"]
        self.told = []
        address = next(pathlib.Path(os.environ["LOCALAPPDATA"]).glob("**/ipc/helper.pipe"))
        self.connect(address)

    def next(self, until):
        frame = super().next(until)
        if frame["type"] == "snapshot":
            self.told.append((time.monotonic(), frame["view"], str(frame["data"].get("state") or "")))
        return frame

    def listen(self, seconds):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            try:
                self.next(end)
            except TimeoutError:
                pass


@step("three rounds")
def _():
    contact()
    while not there("checkCompare"):
        time.sleep(0.5)
    second = Second()
    here = second.ask("subscribe", view="list", params={})
    theirs = [r["conversation_id"] for r in second.views[here["subscription"]]["rows"] if "Bo Lindgren" in json.dumps(r)][0]
    second.sub("details", conversation_id=theirs)
    for turn in range(3):
        click("checkCompare")
        time.sleep(1)
        page_there = second.sub("compare", conversation_id=theirs)
        time.sleep(3)
        r = screen.window().element_info.rectangle
        place = (r.left + 260, r.top + 270, r.left + 740, r.top + 430)
        before = ImageGrab.grab(place, all_screens=True).tobytes()
        slow = []
        second.told.clear()
        looker = threading.Thread(target=lambda: slow.extend(still(9)))
        looker.start()
        ear = threading.Thread(target=lambda: second.listen(9))
        ear.start()
        opened = time.monotonic()
        bo_page(True)
        bo_waits(["words"])
        had = time.monotonic()
        while not drawn(place, before) and time.monotonic() - had < 12:
            time.sleep(0.03)
        say("round", turn + 1, "| Bo has words", round(had - opened, 2), "s after opening | mine drawn", round(time.monotonic() - had, 2), "s later")
        looker.join()
        ear.join()
        say("the app's helper told, seconds after Bo had words:", [(round(at - had, 2), view, state) for at, view, state in second.told])
        second.ask("unsubscribe", subscription=page_there)
        say("the window stood still:", slow)
        push("closeCompare")
        bo_page(False)
        time.sleep(2)


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
