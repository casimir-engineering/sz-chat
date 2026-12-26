"""Is it really this friend: three words on both sides, one's own code scanned by the friend, and locking the computer meanwhile.

compare.py <new installer> <helper> <folder>"""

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


@step("two without the app")
def _():
    one, two = Peer(helper, work, "one"), Peer(helper, work, "two")
    one.ask("set_name", name="One")
    two.ask("set_name", name="Two")
    box, mine = one.sub("list"), two.sub("list")
    two.ask("add_by_id", friends_id=one.friends_id())
    at_one = asking(one.wait(box, asking, 120))[-1]["conversation_id"]
    one.ask("accept_request", conversation_id=at_one)
    at_two = two.wait(mine, lambda d: d.get("rows"), 60)["rows"][0]["conversation_id"]
    time.sleep(8)
    for turn in range(3):
        pages = {one: one.sub("compare", conversation_id=at_one)}
        time.sleep(4)
        pages[two] = two.sub("compare", conversation_id=at_two)
        began, seen = time.monotonic(), {}
        while len(seen) < 2 and time.monotonic() - began < 20:
            for who, key in pages.items():
                try:
                    who.next(time.monotonic() + 0.02)
                except TimeoutError:
                    pass
                if who not in seen and (who.views.get(key) or {}).get("state") == "words":
                    seen[who] = round(time.monotonic() - began, 2)
        say("words after:", {who.name: at for who, at in seen.items()})
        for who, key in pages.items():
            who.ask("unsubscribe", subscription=key)
        time.sleep(2)
    one.stop()
    two.stop()


@step("the contact page")
def _():
    began = time.monotonic()
    contact()
    while not there("checkCompare") and time.monotonic() - began < 40:
        time.sleep(0.5)
    if not there("checkCompare"):
        say("Compare isn't offered before a restart")
        leave()
        start()
        contact()
    shot("contact")
    say("offered:", [w.element_info.name for w in there("checkCompare") + there("checkScan")], "after", round(time.monotonic() - began, 1), "s;", [n for n in names() if "hecked" in n or "erif" in n])


@step("three words")
def _():
    click("checkCompare")
    time.sleep(3)
    shot("waiting")
    say("alone:", named("compare", "closeCompare"))
    bo_page(True)
    state, words, data = bo_waits(["words"])
    began, story = time.monotonic(), []
    while time.monotonic() - began < 6:
        ImageGrab.grab(all_screens=True).save(screen.OUT / f"after-{time.monotonic() - began:.1f}.png")
        time.sleep(0.4)
    shot("words")
    here = [text for name, text in named("compareWord-")]
    there_ = [next(one["names"]["de"] for one in known if one["names"]["en"] == word) for word in words]
    say("Bo reads", words, "| here", here, "| the same in German:", [h.lower() for h in here] == [w.lower() for w in there_])
    say("page:", named("compareT"), named("compare_answer"))
    push("compare_answer-same")
    time.sleep(1)
    bo.ask("compare_answer", conversation_id=chat, round=data["round"], same=True)
    time.sleep(3)
    shot("same")
    say("both the same:", named("compareT"), "| Bo:", bo_waits(["same"])[0])
    push("closeCompare")
    bo_page(False)
    time.sleep(3)
    shot("checked")
    say("contact page:", [n for n in names() if "hecked" in n])


@step("the line in the chat")
def _():
    screen.chat("Bo Lindgren")
    bo_page(True)
    time.sleep(3)
    shot("line")
    say("line:", [n for n in names() if "compare" in n.lower()])
    click("compareNow")
    state, words, data = bo_waits(["words"])
    time.sleep(1)
    push("compare_answer-different")
    time.sleep(2)
    shot("different")
    say("mine different:", named("compare", "closeCompare"), "| Bo:", bo_waits(["they_say_different"])[2]["title"])
    push("compare_again")
    bo.ask("compare_again", conversation_id=chat)
    state, words, data = bo_waits(["words"])
    time.sleep(3)
    say("new words:", words, named("compareWord-"))
    bo.ask("compare_answer", conversation_id=chat, round=data["round"], same=False)
    time.sleep(2)
    shot("bo-different")
    say("Bo different:", named("compare", "closeCompare"), "| Bo:", bo.views[page]["state"])
    push("closeCompare")
    bo_page(False)
    time.sleep(2)
    shot("after-different")


@step("my code")
def _():
    click("menu")
    time.sleep(2)
    click("showOwnCode")
    time.sleep(4)
    shot("code")
    place = next(w for w in everywhere() if (w.element_info.automation_id or "").endswith("ownCodePicture")).element_info.rectangle
    text, found, kind = qrraw.raw(ImageGrab.grab((place.left, place.top, place.right, place.bottom), all_screens=True))
    mine = next((n[1:] for _, n in named("") if (n or "").startswith("@")), "?")
    say("code:", kind, len(found), "bytes; the username is in the text:", mine in text)
    answer = bo.ask("scan_contact", text=text, raw=base64.b64encode(found).decode(), camera=True)
    say("Bo's scan:", answer.get("result"), "|", answer.get("title"))
    time.sleep(4)
    shot("question")
    say("asked:", [n for _, n in named("") if "scan" in (n or "").lower()], named("scan_answer"))
    push("scan_answer-yes")
    time.sleep(3)
    shot("answered")
    say("after Yes:", named("ownCode", "scan_answer"))
    push("closeOwnCode")
    time.sleep(1)


def bo_sees():
    """Whether Bo is told that somebody is on the page: the line in the chat and the button on the contact page."""
    data = bo.views.get(seen_by_bo) or {}
    return bool(data.get("compare_waiting")), bool((data.get("verification") or {}).get("waiting"))


def bo_hears(seconds):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        try:
            bo.next(end)
        except TimeoutError:
            pass


@step("locked meanwhile")
def _():
    global seen_by_bo
    seen_by_bo = bo.sub("details", conversation_id=chat)
    bo_hears(3)
    say("page closed, Bo sees:", bo_sees())
    contact()
    click("checkCompare")
    bo_hears(14)
    say("14 s on the page, not locked, Bo sees:", bo_sees(), "| open:", bool(named("closeCompare")))
    shot("before-the-lock")
    began = time.monotonic()
    say("lock asked:", ctypes.windll.user32.LockWorkStation())
    while any(bo_sees()) and time.monotonic() - began < 30:
        bo_hears(0.3)
    say("after the lock Bo sees:", bo_sees(), round(time.monotonic() - began, 1), "s")
    time.sleep(3)
    running = subprocess.run(["tasklist", "/fi", "imagename eq LogonUI.exe", "/nh"], capture_output=True, text=True).stdout
    say("Windows' lock screen is there:", "LogonUI" in running, "| the page here:", named("closeCompare", "compareT"))


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
