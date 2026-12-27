"""A linked app: contacts but no chat yet, no connection while its chat is open, and what the questions before deleting say.

waits.py <new installer> <helper> <folder>"""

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
from connector import Member
from screen import parts

began, bad = time.monotonic(), []


def say(*what):
    print(f"RESULT [{time.monotonic() - began:5.1f}]", *what, flush=True)


def names():
    return [p.element_info.name for p in parts() if p.is_visible() and p.element_info.name]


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


got = []


def handle(action):
    if action.kind != "message":
        return
    got.append(action.text)
    if action.text.startswith("fine"):
        app.finish(action, "sent")
    elif action.text.startswith("why"):
        app.finish(action, "failed")
    else:
        time.sleep(3600)  # Returning would say that it was sent.


app = Connector.open(work / "demo")
app.link("ok")
app.contacts([Member("max", "Max", start=True), Member("nora", "Nora Berg", start=True)])
must("tab without a chat:", until(lambda: any(t.element_info.name.startswith("Example Chat") for t in parts(control_type="TabItem")), 60))
time.sleep(3)
screen.press(text="Example Chat", kind="TabItem")
time.sleep(3)
say("in it:", names()[-25:])
shot("empty-tab")

now = lambda: int(time.time() * 1000)
app.thread("room", title="Weekend", group=True, can_reply=True, member_count=8)
app.publish("room", "1", thread="Weekend", sender="Mei", sender_id="mei", group=True, can_reply=True, text="Hello all", message_timestamp_ms=now())
app.thread("max", title="Max", can_reply=True)
app.publish("max", "2", thread="Max", sender="Max", can_reply=True, text="Hello you", message_timestamp_ms=now())
threading.Thread(target=app.serve, args=(handle,), daemon=True).start()

WAITING = "Waiting for connection…"
screen.chat("Weekend")
must("members line after:", until(lambda: "8 members" in names(), 40))
shot("group")
# For the first minute it is no news, as long as nothing of one's own waits.
app.link("starting")
time.sleep(20)
must("quiet for now:", "8 members" in names() and WAITING not in names())
must("starting after 20 s and:", until(lambda: WAITING in names() and "8 members" not in names(), 100))
time.sleep(1)
shot("group-starting")
app.link("ok")
must("back after:", until(lambda: "8 members" in names() and WAITING not in names(), 60))
shot("group-ok")

screen.chat("Max")
find(text="Hello you", seconds=40)
for text in ("fine one", "why one", "hold one", "hold two"):
    click("composer")
    screen.typed(text)
    keyboard.send_keys("{ENTER}")
    time.sleep(4)
shot("sent")
app.link("down")
must("own message waits, no connection after:", until(lambda: WAITING in names(), 40))
time.sleep(1)
shot("max-down")
app.link("ok")
must("Max back after:", until(lambda: WAITING not in names(), 60))
shot("max-ok")


def question(name, expected, forbidden=()):
    until(lambda: any("Delete" in n and n.endswith("?") for n in names_all()), 15)
    there = names_all()
    say(name, [n for n in there if n.endswith("?") or n.endswith(".")][-4:])
    shot(name.replace(" ", "-"))
    must(name + " says it:", all(any(e in n for n in there) for e in expected) and not any(any(f in n for n in there) for f in forbidden))


def names_all():
    return [p.element_info.name for w in screen.windows() for p in w.descendants() if p.element_info.name]


def cancel():
    # Not the one of the bar below, while messages are selected.
    [p for w in screen.windows() for p in w.descendants(control_type="Button") if p.element_info.name == "Cancel" and p.is_visible()
     and not (p.element_info.automation_id or "").endswith("stopPicking")][-1].click_input()
    time.sleep(1)


def bubble(text, button="left"):
    """The message itself: the list on the left shows the newest one too."""
    from pywinauto import mouse
    there = [p.element_info.rectangle for p in parts() if p.is_visible() and text in (p.element_info.name or "")]
    edge = window_left()
    there = [r for r in there if r.left - edge > 250 and r.height() < 200]
    say("bubble", text, [str(r) for r in there])
    box = min(there, key=lambda r: r.width() * r.height())
    mouse.click(button, ((box.left + box.right) // 2, (box.top + box.bottom) // 2))
    time.sleep(0.4)


def window_left():
    return screen.window().element_info.rectangle.left


def ask(text):
    bubble(text, "right")
    time.sleep(1)
    click(text="Delete…", kind="MenuItem")


ALREADY = "If it’s already on its way, the others in this chat still get it."
STILL = "Only from SZ Chat. The others in this chat still have it."
ask("fine one")
question("sent", ["Delete this message?", STILL], ["already on its way"])
cancel()
ask("why one")
question("not sent", ["Delete this message?"], ["already on its way", "still have"])
cancel()
ask("hold one")
question("waiting", ["Delete this message?", ALREADY], ["still have"])
cancel()
for more, name, said in (("hold two", "two waiting", "What is already on its way still reaches the others in this chat."),
                         ("fine one", "mixed", "Only from SZ Chat. The others in this chat still have what was sent.")):
    bubble("hold one", "right")
    time.sleep(1)
    click(text="Select", kind="MenuItem")
    time.sleep(1)
    bubble(more)
    time.sleep(1)
    click("deletePicks")
    question(name, ["Delete 2 messages?", said])
    cancel()
    keyboard.send_keys("{ESC}")
    time.sleep(1)
ask("hold two")
until(lambda: any("Delete this message?" in n for n in names_all()), 15)
[p for w in screen.windows() for p in w.descendants(control_type="Button") if p.element_info.name == "Delete" and p.is_visible()][-1].click_input()
must("deleted one gone after:", until(lambda: not any("hold two" in (p.element_info.name or "") for p in parts() if p.is_visible() and p.element_info.rectangle.left - window_left() > 250), 20))
shot("deleted")
say("what the app got:", got)
say("all steps done" if not bad else "FAILED:", *bad)
running.close()
os._exit(1 if bad else 0)
