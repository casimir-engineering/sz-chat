"""Typing, last seen and "Read": the question first, "Not now", the choice in the profile, then what a friend sees when the
window is minimized, closed and the PC is locked.

presence.py <published installer> <new installer> <helper> <folder>"""

import ctypes
import json
import pathlib

here = pathlib.Path(__file__)
source = here.with_name("translate.py").read_text(encoding="utf-8")
source = source[:source.index('@step("menu")')].replace('Peer(helper, work, "bo")', 'Peer(helper, work, "bo", ["chats.presence", "chats.seen"])')
exec(compile(source, "translate.py", "exec"))
view = bo.ask("open_conversation", conversation_id=chat)["subscription"]


def pump(seconds):
    """What Bo sees of Ada meanwhile, each change once."""
    until_, told = time.monotonic() + seconds, []
    while time.monotonic() < until_:
        try:
            bo.next(min(until_, time.monotonic() + 0.5))
        except TimeoutError:
            pass
        label = (bo.views.get(view, {}).get("conversation", {}).get("presence") or bo.views.get(view, {}).get("presence") or {})
        label = label.get("label") if isinstance(label, dict) else label
        if not told or told[-1][1] != label:
            told.append((round(seconds - (until_ - time.monotonic()), 1), label))
    return told


def mine(text):
    """How Bo's own message stands at Bo's."""
    items = [i for i in bo.views.get(view, {}).get("items", []) if text in json.dumps(i, ensure_ascii=False)]
    return [json.dumps({k: v for k, v in i.items() if k in ("status", "state", "delivery", "accessibility_label", "ticks", "read")}, ensure_ascii=False)[:260] for i in items[-1:]]


def head():
    edge = screen.window().element_info.rectangle
    return [w.element_info.name for w in parts(control_type="Text") if w.is_visible() and w.element_info.rectangle.left > edge.left + 345 and w.element_info.rectangle.top < edge.top + 110]


def cards():
    return [w.element_info.name for name in ("privacyAllow", "privacyChoose", "privacyNotNow") for w in there(name)]


@step("before an answer")
def _():
    time.sleep(3)
    say("card:", cards(), [n for n in names() if "typing" in n.lower() or "last seen" in n.lower()][:3])
    shot("card")
    bo.ask("set_privacy", read=True, typing=True, last_seen=True)
    bo.ask("set_active", active=True)
    write("Before the answer")
    time.sleep(3)
    bo.ask("set_typing", conversation_id=chat, what="text")
    time.sleep(2)
    say("Ada sees:", head(), "Bo sees:", pump(4), mine("Before the answer"))


@step("not now")
def _():
    click("privacyNotNow")
    time.sleep(2)
    say("card after Not now:", cards())
    find("composer").click_input()
    typed("I am writing")
    say("Bo sees while Ada types:", pump(5))
    write("After not now")
    say("Bo sees:", pump(5), mine("After not now"))
    leave()
    start()
    time.sleep(3)
    say("after a restart, card:", cards())
    shot("not-now")


@step("on in the profile")
def _():
    click("menu")
    time.sleep(1)
    click("privacySettings")
    time.sleep(1)
    shot("privacy")
    say("window:", [n for n in names() if n][:14], [w.iface_toggle.CurrentToggleState for w in parts(control_type="CheckBox") if w.is_visible()][:3])
    for name in ("read", "typing", "last_seen"):
        box_ = find(name)
        if not box_.iface_toggle.CurrentToggleState:
            box_.click_input(coords=(12, box_.element_info.rectangle.height() // 2))
            time.sleep(0.4)
    shot("privacy-on")
    click("privacyDone")
    time.sleep(2)
    screen.chat("Bo Lindgren")
    say("Bo sees:", pump(8))
    bo.ask("set_active", active=False)
    time.sleep(1)
    bo.ask("set_active", active=True)
    time.sleep(3)
    say("Ada sees:", head())
    bo.ask("set_typing", conversation_id=chat, what="text")
    time.sleep(2)
    say("Ada sees while Bo types:", head(), [n for n in names() if "typing" in n.lower()])
    shot("typing")
    find("composer").click_input()
    typed(" more")
    say("Bo sees while Ada types:", pump(9))
    write("With everything on")
    say("Bo sees:", pump(6), mine("With everything on"))
    keyboard.send_keys("{ENTER}")
    time.sleep(4)
    data = bo.wait(view, lambda d: "I am writing more" in json.dumps(d), 20)
    last = [i for i in data["items"] if "I am writing more" in json.dumps(i)][-1]
    try:
        bo.ask("seen", conversation_id=chat, item_id=last.get("id") or last.get("item_id"))
    except AssertionError as error:
        say("seen:", str(error)[:200], list(last)[:12])
    bo.ask("mark_read", conversation_id=chat)
    time.sleep(6)
    say("Ada's message:", [n for n in names() if "I am writing" in n])
    shot("read")


@step("minimized, back, closed")
def _():
    screen.window().minimize()
    say("minimized:", pump(12))
    write("While minimized")
    say("Bo sees:", pump(6), mine("While minimized"))
    subprocess.Popen([str(home / "SZ Chat.exe")])
    say("back:", pump(8), mine("While minimized"))
    screen.window().close()
    say("closed:", pump(12))
    subprocess.Popen([str(home / "SZ Chat.exe")])
    say("back:", pump(8))


@step("another program in front")
def _():
    subprocess.Popen(["notepad.exe"])
    say("another program in front:", pump(10))
    subprocess.run(["taskkill", "/F", "/IM", "notepad.exe"], capture_output=True)
    subprocess.Popen([str(home / "SZ Chat.exe")])
    say("back:", pump(8))


say("locked:", ctypes.windll.user32.LockWorkStation())
say("locked:", pump(15))
write("While locked")
say("Bo sees:", pump(6), mine("While locked"))
say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
