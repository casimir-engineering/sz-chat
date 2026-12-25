"""Everybody from a linked app in Contacts, and the first message to somebody without a chat.

book.py <new installer> <helper> <folder>"""

import pathlib

source = pathlib.Path(__file__).with_name("needs.py").read_text(encoding="utf-8")
exec(compile(source[:source.index("taps, asked = [], store.asked")], "needs.py", "exec"))
from connector import Member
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


BOOK = [Member("ada", "Ada Berg", chat="dm-ada"), Member("theo", "Theo Fjord", start=True), Member("zoe", "Zoe 林", start=True)]
got = []


def handle(action):
    got.append((action.kind, action.message_id, getattr(action, "text", None)))
    if action.kind == "start":
        app.thread("dm-theo", title="Theo Fjord", can_reply=True, features=("photo", "quote", "react"))
        app.contacts([BOOK[0], Member("theo", "Theo Fjord", chat="dm-theo"), BOOK[2]])
    elif action.kind == "message":
        app.finish(action, "sent", message_id="own-" + action.reply_id)


@step("the list")
def _():
    app.thread("dm-ada", title="Ada Berg", can_reply=True, features=("photo", "quote", "react"))
    app.publish("dm-ada", "a1", thread="Ada Berg", sender="Ada Berg", sender_id="ada", can_reply=True, text="Hello there", message_timestamp_ms=int(time.time() * 1000))
    app.contacts(BOOK)
    threading.Thread(target=app.serve, args=(handle,), daemon=True).start()
    time.sleep(10)
    click("contacts")
    time.sleep(2)
    screen.press(text="Example Chat", kind="TabItem")
    time.sleep(3)
    shot("book")
    say("people:", [n for n in names() if any(w in n for w in ("Ada", "Theo", "Zoe", "No contacts", "People you"))])


@step("a first message")
def _():
    [w for w in parts() if w.is_visible() and "Theo" in (w.element_info.name or "")][-1].click_input()
    time.sleep(2)
    shot("person")
    say("page:", [n for n in names() if n in ("Message", "Theo Fjord")])
    click("startChat")
    time.sleep(6)
    shot("started")
    say("asked the app:", got)
    click("composer")
    screen.typed("Good morning")
    keyboard.send_keys("{ENTER}")
    time.sleep(6)
    say("then:", got[1:], [n for n in names() if "Good morning" in n])
    shot("first-message")


@step("a chat without messages")
def _():
    app.thread("quiet", title="Quiet bay", group=True, can_reply=True, features=("photo", "quote", "react"))
    time.sleep(5)
    keyboard.send_keys("{ESC}")
    time.sleep(1)
    say("in the list:", [n for n in names() if "Quiet" in n])
    shot("quiet-list")
    screen.chat("Quiet bay", 15)
    time.sleep(1.5)
    say("in it:", [n for n in names() if "No messages" in n or "Older ones" in n or "Start the" in n])
    shot("quiet")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
