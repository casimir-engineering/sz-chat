"""Writing to a contact of a linked app straight from a group, without a chat with them yet: from their message and from the
list of members; one that takes a while, one that fails first; who has a chat already, and who is no contact.

from_group.py <new installer> <helper> <folder>"""

import pathlib

here = pathlib.Path(__file__)
source = here.with_name("book.py").read_text(encoding="utf-8")
exec(compile(source[:source.index("BOOK = [")], "book.py", "exec"))

FEATURES = ("photo", "quote", "react")
people = {"ada": "Ada Berg", "theo": "Theo Fjord", "zoe": "Zoe 林", "vera": "Vera Sand"}
chats, got, fail = {"ada"}, [], [True]


def book():
    app.contacts([Member(k, n, chat="dm-" + k if k in chats else None, start=k not in chats) for k, n in people.items()])


def handle(action):
    got.append((round(time.monotonic() - began, 1), action.kind, action.thread_id, action.message_id, action.text or None))
    if action.kind == "start":
        who = action.message_id
        if who == "vera" and fail:
            fail.clear()
            raise RuntimeError
        if who == "zoe":
            time.sleep(8)
        chats.add(who)
        app.thread("dm-" + who, title=people[who], can_reply=True, features=FEATURES)
        book()
    elif action.kind == "message":
        app.finish(action, "sent", message_id="own-" + action.reply_id)


def there(name):
    return [w for w in parts() if (w.element_info.automation_id or "").split(".")[-1] == name and w.is_visible()]


def wait(check, seconds):
    began_ = time.monotonic()
    while time.monotonic() - began_ < seconds:
        if check():
            return round(time.monotonic() - began_, 1)
        time.sleep(0.2)
    return None


def right(what, good):
    if not good:
        failed.append(what)
        say("NOT RIGHT:", what)


def page():
    """What is on the person's page, None without one."""
    if not there("closePerson"):
        return None
    return {"start": bool(there("startChat")), "message": bool(there("messagePerson")), "state": [w.element_info.name for w in there("startState")]}


def head():
    return [w.element_info.name for w in there("title")]


def starts(who):
    return [g for g in got if g[1] == "start" and g[3] == who]


def sender(name):
    screen.chat("Chess club")
    time.sleep(1.5)
    [w for w in there("sender") if w.element_info.name == name][-1].click_input()
    say("page after", wait(page, 15), "s")
    time.sleep(1)


def member(name):
    screen.chat("Chess club")
    time.sleep(1.5)
    click("members")
    time.sleep(3)
    click(text="Find members")
    screen.typed(name.split()[0])
    time.sleep(1)
    edge = screen.window().element_info.rectangle.left
    found = [w for w in parts() if w.is_visible() and w.element_info.name == name and w.element_info.rectangle.left > edge + 330]
    found[-1].click_input()
    say("page after", wait(page, 15), "s")
    time.sleep(1)


def close():
    if there("closePerson"):
        click("closePerson")
        time.sleep(1)


@step("the group")
def _():
    app.thread("dm-ada", title="Ada Berg", can_reply=True, features=FEATURES)
    app.publish("dm-ada", "a1", thread="Ada Berg", sender="Ada Berg", sender_id="ada", can_reply=True, text="Hello there", message_timestamp_ms=int(time.time() * 1000))
    app.thread("club", title="Chess club", group=True, can_reply=True, features=FEATURES, member_count=6)
    app.members("club", [Member("me", "Me", me=True), Member("ada", "Ada Berg", chat="dm-ada"), Member("theo", "Knight rider"),
                         Member("zoe", "Zoe 林"), Member("vera", "Vera Sand"), Member("kim", "Kim Holt")])
    for i, (who, name) in enumerate((("ada", "Ada Berg"), ("theo", "Knight rider"), ("kim", "Kim Holt"))):
        app.publish("club", f"c{i}", thread="Chess club", sender=name, sender_id=who, group=True, can_reply=True, text=f"Hello from {name}", message_timestamp_ms=int(time.time() * 1000))
    book()
    threading.Thread(target=app.serve, args=(handle,), daemon=True).start()
    time.sleep(8)
    screen.chat("Chess club")
    time.sleep(2)
    shot("club")


@step("from a message")
def _():
    sender("Knight rider")
    shot("theo")
    say("page:", page(), [n for n in names() if "Theo" in n or "Knight" in n])
    right("Message for a contact without a chat", page()["start"])
    click("startChat")
    opened = wait(lambda: "Theo Fjord" in head() and not page(), 20)
    time.sleep(1)
    shot("theo-chat")
    say("chat open after", opened, "s:", head(), "asked the app:", got)
    right("the chat opens", opened is not None)
    right("asked once", len(starts("theo")) == 1)
    click("composer")
    screen.typed("Good morning")
    keyboard.send_keys("{ENTER}")
    wait(lambda: any(g[1] == "message" for g in got), 15)
    time.sleep(1)
    shot("theo-written")
    sent = [g for g in got if g[1] == "message"]
    say("the app got:", sent)
    right("the message goes to the new chat", len(sent) == 1 and sent[0][2] == "dm-theo" and sent[0][4] == "Good morning")
    sender("Knight rider")
    say("the page now:", page())
    before = len(got)
    click("messagePerson")
    time.sleep(2)
    say("Message leads to:", head())
    right("now the chat is there", "Theo Fjord" in head() and not [g for g in got[before:] if g[1] == "start"])


@step("from the list of members, slowly")
def _():
    member("Zoe 林")
    shot("zoe")
    say("page:", page())
    right("Message in the list of members", page()["start"])
    click("startChat")
    time.sleep(2)
    shot("zoe-waits")
    say("while the app works on it:", page())
    right("says that it opens", page() and page()["state"] == ["Opening the chat…"] and not page()["start"])
    opened = wait(lambda: "Zoe 林" in head() and not page(), 25)
    time.sleep(1)
    shot("zoe-chat")
    say("chat open after", opened, "s:", head())
    right("the slow chat opens", opened is not None)
    right("asked once, slowly", len(starts("zoe")) == 1)


@step("it fails, then works")
def _():
    member("Vera Sand")
    click("startChat")
    said = wait(lambda: page() and page()["state"] and "Opening" not in page()["state"][0], 20)
    shot("vera-failed")
    say("failed after", said, "s:", page())
    right("says that it failed and offers it again", said is not None and page()["start"])
    click("startChat")
    opened = wait(lambda: "Vera Sand" in head() and not page(), 20)
    shot("vera-chat")
    say("second time: chat open after", opened, "s; asked:", starts("vera"))
    right("the second time it opens", opened is not None and len(starts("vera")) == 2)


@step("with a chat, and no contact")
def _():
    before = len(got)
    sender("Ada Berg")
    say("Ada, who has a chat:", page())
    right("Ada: her chat", page()["message"] and not page()["start"])
    click("messagePerson")
    time.sleep(2)
    say("leads to:", head())
    right("Ada: opens", "Ada Berg" in head())
    sender("Kim Holt")
    shot("kim")
    say("Kim, who is no contact:", page())
    right("Kim: no button", not page()["start"] and not page()["message"])
    close()
    right("nobody was asked", not [g for g in got[before:] if g[1] == "start"])


for line in got:
    say("asked of the app:", line)
say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(1 if failed else 0)
