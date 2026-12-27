"""Adding a contact in a linked app: what somebody types says what the made-up app answers. Each once, by mouse and keyboard.

add.py <new installer> <helper> <folder>"""

import os
import pathlib

source = pathlib.Path(__file__).with_name("apps.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("the menu of the tab")')], "apps.py", "exec"))
from connector import AddContact, Found, Member
from pywinauto import keyboard

HOUR = 3_600_000
LONG = "Marie-Helene “Mimi” de la Tour-d’Auvergne 🦊🌻 张伟丽 and quite a long name after it"
NAMES = {"lena": "Lena", "long": LONG, "max": "Max", "me": "Me", "slow": "Sloane", "changed": "Robin", "unsure": "Ute"}
searches, requests, contacts, chats = [], [], {"max": "Max"}, {"max"}


def people():
    app.contacts([Member(k, n, username=k, chat=k if k in chats else None) for k, n in contacts.items()])


def handle(a):
    if a.kind == "find":
        word = "lena" if a.by == "phone" else a.text.lower()
        searches.append((a.by, a.text))
        if word == "later":
            return app.not_found(a, "later", until=int(time.time() * 1000) + 2 * HOUR)
        if word == "needs":
            app.needs_you("confirm", title="Confirm that it’s you", text="Open Example Chat on your phone and answer the question there.")
            return app.not_found(a, "needs_you")
        if word == "refused":
            return app.not_found(a, "refused", words="Searching is switched off for your account.")
        if word not in NAMES:
            return app.not_found(a)
        if word == "slow":
            time.sleep(10)
        return app.found(a, Found(word, NAMES[word], line="Hamburg", picture=image.read_bytes(), contact=word if word in contacts else None,
                                  chat=word if word in chats else None, me=word == "me"))
    if a.kind == "add":
        requests.append((a.message_id, a.text, a.remark, a.reply_id))
        return app.added(a, {"changed": "changed", "unsure": "unsure"}.get(a.message_id, "sent"))
    if a.kind == "message":
        app.finish(a, "sent", message_id="own-" + a.reply_id)


def texts(*wanted):
    """What the parts of the page with these names say."""
    found = {}
    for w in parts():
        name = (w.element_info.automation_id or "").split(".")[-1]
        if (name.startswith("reach") if not wanted else name in wanted) and w.is_visible():
            found[name] = w.element_info.name or ""
    return found


def expect(what, right, seconds=12):
    began_ = time.monotonic()
    while True:
        seen = texts()
        if right(seen):
            return say(what, round(time.monotonic() - began_, 1), "s", {k: v for k, v in seen.items() if k in ("reachName", "reachLine", "reachTitle", "reachText", "reachNote") or k.startswith("reach-")})
        if time.monotonic() - began_ > seconds:
            failed.append(what)
            return say("NOT RIGHT:", what, seen)
        time.sleep(0.3)


def look(word):
    click("reachValue")
    keyboard.send_keys("^a{BACKSPACE}")
    screen.typed(word)
    click("reachSearch")


def has(*words):
    return lambda seen: all(any(word in v for v in seen.values()) for word in words)


image = work / "face.png"
Image.effect_mandelbrot((400, 400), (-2, -1.2, 1, 1.2), 90).convert("RGB").resize((96, 96)).save(image)
app.icon(image, scheme="szchat-demo", add_contact=AddContact(by=("username", "phone"), labels={"username": "Example ID"}, asks=True,
                                                             greeting=100, own_greeting=True, remark=40))
app.thread("max", title="Max", can_reply=True)
people()
threading.Thread(target=app.serve, args=(handle,), daemon=True).start()


@step("the page")
def _():
    time.sleep(6)
    tab()[0].click_input()
    time.sleep(1)
    click(text="Contacts", kind="Button")
    time.sleep(1)
    [w for w in parts(control_type="TabItem") if "Example Chat" in (w.element_info.name or "") and "contactTabs" in (w.element_info.automation_id or "")][0].click_input()
    find("contactsNew", seconds=30)
    shot("contacts")
    click("contactsNew")
    find("reachValue")
    shot("page")
    say("page:", texts())


@step("somebody found and asked")
def _():
    look("lena")
    expect("found:", has("Lena", "Hamburg"))
    shot("found")
    click("reachGreeting")
    screen.typed("Hello from the harbour{ENTER}")
    time.sleep(2)
    if requests:
        failed.append("Return alone sent a request")
    click("reach-add_contact")
    time.sleep(4)
    shot("asked")
    say("asked:", texts(), requests)
    if len(requests) != 1:
        failed.append("not one request")


for word, *there in (("nobody", ), ("later", ), ("needs", ), ("refused", "switched off"), ("me", ), ("max", "Max"), ("long", "Mimi")):
    @step(word)
    def _():
        before = len(searches)
        look(word)
        expect(word + ":", lambda seen: len(searches) == before + 1 and seen.get("reachSearch") is not None and has(*there)(seen)
               and any(seen.get(k) for k in ("reachTitle", "reachText")) or there and has(*there)(seen))
        time.sleep(1)
        shot(word)
        say(word, "in full:", texts())
        if word == "needs":
            app.needs_you_done("confirm")


@step("a phone number")
def _():
    click("reachBy-phone")
    click("reachValue")
    screen.typed("{+}49 30 1234567")
    time.sleep(1)
    shot("phone")
    say("country and number:", texts(), [w.window_text() for w in parts(control_type="Edit") if w.is_visible()])
    click("reachSearch")
    expect("by phone:", has("Lena"))
    say("the app was asked for:", searches[-1])
    click("reachBy-username")


@step("after the button")
def _():
    for word in ("changed", "unsure"):
        look(word)
        expect(word + " found:", has(NAMES[word]))
        click("reach-add_contact")
        time.sleep(4)
        shot(word)
        say(word, "after the button:", texts())


@step("closed while it searches")
def _():
    look("slow")
    time.sleep(1)
    click("closeReach")
    time.sleep(12)
    shot("closed")
    if texts():
        failed.append("the page came back")


@step("accepted")
def _():
    contacts["lena"] = "Lena"
    chats.add("lena")
    app.thread("lena", title="Lena", can_reply=True)
    people()
    shot("waiting")
    say("before:", [n for n in names() if "Lena" in n])
    app.contact_request(requests[0][3], "accepted", contact="lena", thread_id="lena")
    try:
        screen.toast("Accepted your request", 20)
        say("notification: there")
    except TimeoutError:
        say("notification: none seen", screen.notices())
    shot("accepted")
    say("after:", [n for n in names() if "Lena" in n])


@step("a failure that is known only later")
def _():
    app.publish("room", "own-first", thread="Weekend 周末", sender="Me", group=True, can_reply=True, from_me=True, text="Written in the app itself",
                message_timestamp_ms=int(time.time() * 1000))
    late = []
    app.finish_plain, app.finish = app.finish, lambda a, status="sent", message_id=None: (late.append(a), app.finish_plain(a, "submitted"))
    click(text="Chats", kind="Button") if not any("Weekend" in n for n in names()) else None
    screen.chat("Weekend")
    click("composer")
    screen.typed("This one fails later{ENTER}")
    time.sleep(5)
    line = lambda: [n for n in names() if "This one fails later" in n]
    say("not known yet:", line())
    shot("not-known-yet")
    app.finish_plain(late[0], "failed")
    time.sleep(5)
    shot("failed-later")
    say("then failed:", line())
    if not any("Not sent" in n for n in line()):
        failed.append("not sent, known later")


say("searches:", searches)
say("requests:", [r[:3] for r in requests])
if len(requests) != 3:
    failed.append("requests: %d, not 3" % len(requests))
say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(1 if failed else 0)
