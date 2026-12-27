"""An own message in a linked chat is changed once, where that is taking it back and sending it anew.

edit.py <installer> <helper> <folder>"""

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
# The connector in this branch doesn't know the limit yet.
for name, old, more in (("bridge.py", "'reaction_choices','expires_s'}", "'reaction_choices','expires_s','recall_ms','resend'}"),
                        ("friends-sink/friends_sink.py", '"expires_s", "forget"', '"expires_s", "recall_ms", "resend", "forget"')):
    anchor = "for name, old, new in ("
    assert anchor in source
    source = source.replace(anchor, anchor + f"\n        ({name!r}, {old!r}, {more!r}),", 1)
exec(compile(source[:source.index('app = Connector.open(work / "demo")')], "linked.py", "exec"))

got, bad = [], []


def must(what, good):
    print("RESULT", what, bool(good), flush=True)
    if not good:
        bad.append(what)
        shot("bad-" + str(len(bad)))


def until(check, seconds=30):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if check():
            return True
        time.sleep(0.3)
    return False


def handle(action):
    got.append((action.kind, action.text))
    print("RESULT the app got", got[-1], flush=True)
    if action.kind == "edit":
        app.recall(action.thread_id, action.message_id)
        app.publish("max", "new-1", thread="Max", sender="Me", text=action.text, from_me=True, reply_id=action.reply_id)
        app.finish(action, "sent", "new-1")
    elif action.kind == "message":
        app.finish(action, "sent", "net-1")


app = Connector.open(work / "demo")
plain_frame = app._frame


def frame(**fields):
    if fields.get("kind") == "thread":
        fields.update(recall_ms=600000, resend=True)
    return plain_frame(**fields)


app._frame = frame
app.thread("max", title="Max", can_reply=True, features=("recall", "edit"))
app.publish("max", "1", thread="Max", sender="Max", can_reply=True, text="Hello", message_timestamp_ms=int(time.time() * 1000))
threading.Thread(target=app.serve, args=(handle,), daemon=True).start()
screen.chat("Max")
find(text="Hello", seconds=60)
click("composer")
keyboard.send_keys("Tea{ENTER}")
must("sent:", until(lambda: ("message", "Tea") in got))
time.sleep(3)
click(text="Tea", button="right")
time.sleep(1)
shot("menu")
click(text="Edit", kind="MenuItem")
time.sleep(1)
click("composer")
keyboard.send_keys("^aCoffee{ENTER}")
time.sleep(2)
shot("question")
must("nothing goes out before the answer:", not [g for g in got if g[0] == "edit"])
[p for w in screen.windows() for p in w.descendants(control_type="Button") if p.element_info.name == "Send" and p.is_visible()][-1].click_input()
must("changed:", until(lambda: ("edit", "Coffee") in got))
time.sleep(4)
must("the field is empty:", not (find("composer").window_text() or "").strip())
must("once:", len([g for g in got if g[1] == "Coffee"]) == 1)
shot("changed")
print("RESULT bad:", bad, flush=True)
os._exit(bool(bad))
