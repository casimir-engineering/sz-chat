"""Translating all chats of a linked app: the menu of its tab, the question, and messages that come in after it.

apps.py <new installer> <helper> <folder>"""

import pathlib

source = pathlib.Path(__file__).with_name("needs.py").read_text(encoding="utf-8")
exec(compile(source[:source.index("taps, asked = [], store.asked")], "needs.py", "exec"))
from screen import parts

began, failed, count = time.monotonic(), [], 1


def say(*words):
    print(f"RESULT [{time.monotonic() - began:5.1f}]", *words, flush=True)


def tell(text, thread="room", title="Weekend 周末"):
    global count
    count += 1
    app.publish(thread, str(count), thread=title, sender="Mei", sender_id="mei", group=True, can_reply=True, text=text,
                message_timestamp_ms=int(time.time() * 1000))


def names():
    return [w.element_info.name or "" for w in parts() if w.is_visible()]


def until(words, seconds):
    began = time.monotonic()
    while time.monotonic() - began < seconds:
        for name in names():
            if any(word in name for word in words):
                return round(time.monotonic() - began, 1), name[:200]
        time.sleep(0.3)
    return None


def watch(words, seconds=14):
    began, last, story = time.monotonic(), None, []
    while time.monotonic() - began < seconds:
        now = sorted({n[:120] for n in names() if any(word in n for word in words)})
        if now != last:
            story.append((round(time.monotonic() - began, 1), now))
            last = now
        time.sleep(0.2)
    return story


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
            for _ in range(3):
                keyboard.send_keys("{ESC}")
                time.sleep(0.7)
    return run


def tab():
    return [w for w in parts() if (w.element_info.name or "").startswith("Example Chat") and w.is_visible()]


@step("the menu of the tab")
def _():
    time.sleep(6)
    app.thread("second", title="Harbour crew", group=True, can_reply=True, features=("photo", "quote", "react"))
    tell("Der Hafen ist heute geschlossen.", "second", "Harbour crew")
    time.sleep(6)
    shot("tabs")
    say("tab:", [(w.element_info.control_type, w.element_info.name) for w in tab()])
    tab()[0].click_input(button="right")
    time.sleep(1)
    shot("tab-menu")
    say("menu:", [w.element_info.name for w in parts(control_type="MenuItem")])
    click(text="Translate all chats", kind="MenuItem")
    time.sleep(1.5)
    shot("question-one")
    say("asks:", [n for n in names() if "server" in n or "chats?" in n])


@step("the answers")
def _():
    for turn in range(2):
        yes = [b for b in parts(control_type="Button") if b.element_info.name == "Translate" and b.is_visible()]
        if not yes:
            break
        yes[-1].click_input()
        time.sleep(1.5)
        shot(f"after-answer-{turn + 1}")
        say("then:", [n for n in names() if "server" in n or "chats?" in n or "now appears" in n])


@step("messages that come")
def _():
    screen.chat("Weekend 周末")
    time.sleep(2)
    tell("Der Schlüssel liegt unter der blauen Matte.")
    say("in the open chat:", watch(["Schlüssel", "key is", "New message", "message…"]))
    shot("open-chat")
    tell("Das Schiff kommt am Freitag an.", "second", "Harbour crew")
    say("in the list:", watch(["Schiff", "ship", "Harbour crew"]))
    shot("other-chat")
    app.thread("third", title="New neighbours", group=True, can_reply=True, features=("photo", "quote", "react"))
    tell("Wir haben morgen ein Fest im Garten.", "third", "New neighbours")
    say("in a chat that is new:", watch(["Fest", "party", "New neighbours"]))
    shot("new-chat")


@step("off again")
def _():
    tab()[0].click_input(button="right")
    time.sleep(1)
    shot("tab-menu-on")
    click(text="Translate all chats", kind="MenuItem")
    time.sleep(1.5)
    tell("Der Hund schläft im Garten.")
    say("untranslated again:", watch(["Hund", "dog"], 9))
    shot("off")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
