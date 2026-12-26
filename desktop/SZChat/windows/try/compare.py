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
    time.sleep(2)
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
    time.sleep(1)
    bo.ask("compare_answer", conversation_id=chat, round=data["round"], same=False)
    time.sleep(3)
    shot("different")
    say("both different:", named("compare", "closeCompare"), "| Bo:", bo.views[page]["state"])
    push("closeCompare")
    bo_page(False)
    time.sleep(1)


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


@step("locked meanwhile")
def _():
    contact()
    click("checkCompare")
    bo_page(True)
    bo_waits(["words"], 40)
    calm = time.monotonic() + 10
    while time.monotonic() < calm:
        try:
            bo.next(calm)
        except TimeoutError:
            pass
    say("ten seconds on the page, not locked:", bo.views[page]["state"], "| open:", bool(named("closeCompare")))
    shot("before-the-lock")
    began = time.monotonic()
    say("lock asked:", ctypes.windll.user32.LockWorkStation())
    data = bo.wait(page, lambda d: d.get("state") != "words", 30)
    say("Bo's page says", data["state"], round(time.monotonic() - began, 1), "s after the lock |", data.get("title"))
    time.sleep(3)
    running = subprocess.run(["tasklist", "/fi", "imagename eq LogonUI.exe", "/nh"], capture_output=True, text=True).stdout
    say("Windows' lock screen is there:", "LogonUI" in running, "| the page here:", named("closeCompare", "compareT"))


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
