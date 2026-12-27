"""A linked app says that nothing of its chats may go to an AI: translation goes, also out of an open menu, and the Assistant stops
and no longer knows the chat. Undo still takes back what it did before. The Assistant talks to a stand-in on this machine.

no_ai.py <new installer> <helper> <folder>"""

import base64
import json
import os
import pathlib

here = pathlib.Path(__file__)
source = here.with_name("apps.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("the menu of the tab")')], "apps.py", "exec"))
from http.server import BaseHTTPRequestHandler
from pywinauto import keyboard
from screen import typed

HOSTS = pathlib.Path(r"C:\Windows\System32\drivers\etc\hosts")
arrive = here.with_name("arrive.py").read_text(encoding="utf-8")
place = arrive[arrive.index("def stand_in"):arrive.index("calls, mood")]
old = place[place.index('            texts = json.loads'):place.index('            try:\n')]
exec(compile(place.replace(old, "            data = json.dumps(speak(asked)).encode()\n"), "arrive.py", "exec"))
spoken = []
small = work / "small.png"
Image.new("RGB", (64, 64), "teal").save(small)


def ai(allowed):
    record = {"kind": "app", "source": store.source, "event_id": "icon", "timestamp_ms": int(time.time() * 1000), "app_name": "Example Chat",
              "icon": base64.b64encode(small.read_bytes()).decode(), "scheme": "szchat-demo", "ai": allowed}
    conversation = store.devices()[0]["conversation"]
    running._job(lambda: friends_sink.send_events(running.ipc, conversation, [record]))
    say("ai", "on" if allowed else "off")


def use(name, **fields):
    return {"choices": [{"finish_reason": "tool_calls", "message": {"role": "assistant", "content": None, "tool_calls": [
        {"id": f"c{len(spoken)}", "type": "function", "function": {"name": name, "arguments": json.dumps(fields)}}]}}]}


def speak(asked):
    """What the model would say: it looks for the chat, then writes to it or mutes it."""
    talk = asked["messages"]
    since = next(n for n in range(len(talk) - 1, -1, -1) if talk[n]["role"] == "user")
    question, done = str(talk[since]["content"]), sum(m["role"] == "assistant" for m in talk[since + 1:])
    results = [str(m["content"]) for m in talk[since + 1:] if m["role"] == "tool"]
    spoken.append((round(time.monotonic() - began, 1), question[-40:], done, results[-1][:300] if results else "", "Weekend" in json.dumps(talk, ensure_ascii=False)))
    if done == 0:
        return use("find_chats")
    if done == 1:
        found = [c for c in json.loads(results[-1]).get("chats", []) if c.get("tab") == "Example Chat"]  # it isn't told the name
        if found and "write" in question:
            return use("write_message", chat=found[0]["chat"], text="Harbour at nine")
        if found and "quiet" in question:
            return use("chat_change", chats=[found[0]["chat"]], muted=True)
    return {"choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": "That is done."}}]}


def there(name):
    return [w for w in parts() if (w.element_info.automation_id or "").split(".")[-1] == name and w.is_visible()]


def items():
    return [w.element_info.name for w in parts(control_type="MenuItem") if w.is_visible()]


def about():
    """Everything on the window that has to do with translating or the Assistant."""
    return sorted({n for n in names() if any(k in n for k in ("ranslat", "original messages", "Ask"))})


def bubble(start):
    until_ = time.monotonic() + 30
    while time.monotonic() < until_:
        edge = screen.window().element_info.rectangle.left
        found = [w for w in parts(control_type="Text") if (w.element_info.name or "").startswith(start) and w.element_info.rectangle.left > edge + 330]
        if found:
            return found[-1]
        time.sleep(0.4)
    raise TimeoutError(start)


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


def row():
    side("Example Chat")
    edge = screen.window().element_info.rectangle.left
    found = [w.element_info.name for w in parts(control_type="Button") if w.is_visible() and "Weekend" in (w.element_info.name or "") and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200]
    side("Chats")
    return found


def away():
    """Closes a menu. Without one, Escape would close the chat."""
    if [n for n in items() if n != "System"]:
        keyboard.send_keys("{ESC}")
        time.sleep(0.6)


def side(name):
    [w for w in parts(control_type="TabItem") if w.is_visible() and (w.element_info.name or "").startswith(name)][0].click_input()
    time.sleep(1.5)


def tab_menu():
    tab()[0].click_input(button="right")
    time.sleep(1)
    found = items()
    away()
    return found


@step("allowed")
def _():
    ai(True)
    screen.chat("Weekend")
    tell("Der Hafen ist heute wegen Sturm geschlossen, wir treffen uns am Bahnhof.")
    say("offered after", wait(lambda: any("ranslate" in n for n in about()), 20), "s:", about())
    found = tab_menu()
    say("menu of the tab:", found)
    right("offered on the tab before", any("Translate" in n for n in found))
    shot("allowed")


@step("off while the menu of a message is open")
def _():
    bubble("Der Hafen").click_input(button="right", coords=(12, 8))
    time.sleep(1)
    before = items()
    say("menu of the message:", before)
    shot("menu")
    right("offered on the message before", any("Translate" in n for n in before))
    ai(False)
    gone = wait(lambda: not any("ranslat" in n for n in items()), 10)
    say("out of the open menu after", gone, "s:", items())
    shot("menu-off")
    right("out of the open menu", gone is not None)
    away()
    bubble("Der Hafen").click_input(button="right", coords=(12, 8))
    time.sleep(1)
    again = items()
    away()
    found = tab_menu()
    say("opened again:", again, "tab:", found, "left on the window:", about())
    shot("off")
    right("nothing left", not any("ranslat" in n for n in again + found + about()) and not there("assistantHere"))


@step("on again")
def _():
    ai(True)
    back = wait(lambda: there("assistantHere"), 10)
    bubble("Der Hafen").click_input(button="right", coords=(12, 8))
    time.sleep(1)
    say("back after", back, "s:", about(), items())
    right("back again", back is not None and any("Translate" in n for n in items()))
    away()


def ask(text, ends, seconds=30):
    field = [w for w in parts() if w.element_info.name == "Message the assistant" and w.is_visible()][0]
    field.click_input()
    typed(text)
    keyboard.send_keys("{ENTER}")
    until_ = time.monotonic() + seconds
    while time.monotonic() < until_ and not ends():
        asks = [w.element_info.name for w in there("assistantQuestion")]
        if asks and not asks[-1].startswith("Send to"):
            say("it asks first:", asks)
            shot("asks-first")
            click("assistantYes")
        time.sleep(0.4)
    time.sleep(1)


@step("the assistant")
def _():
    stand_in()
    side("Chats")
    click("assistant")
    time.sleep(1.5)
    if not there("assistantAgentName"):
        click("assistantSettings")
    click("assistantEnterKey")
    time.sleep(1)
    find("pictureKey")
    typed("not-a-real-key")
    click("saveKey")
    time.sleep(1.5)
    click("assistantSettingsSave")
    time.sleep(1.5)
    shot("assistant")


@step("off while it asks whether to send")
def _():
    card = lambda: [w.element_info.name for w in there("assistantQuestion") if w.element_info.name.startswith("Send to")]
    ask("Please write to the weekend group", card)
    say("card:", card())
    shot("card")
    right("the card came", bool(card()))
    count_ = len(spoken)
    ai(False)
    gone = wait(lambda: not card(), 10)
    time.sleep(4)
    say("card gone after", gone, "s; asked of the service since:", spoken[count_:], "it says:", [n for n in names() if any(k in n.lower() for k in ("stopped", "done", "try again"))])
    shot("card-off")
    right("the card went", gone is not None)
    right("nothing more goes to the service", len(spoken) == count_)
    ask("Please write to the weekend group", lambda: "That is done." in names())
    say("asked again:", spoken[count_:])
    shot("asked-again")
    right("it finds the chat no more", not any("Example Chat" in s[3] for s in spoken[count_:]))


@step("muted, off, Undo")
def _():
    ai(True)
    time.sleep(4)
    say("row before:", row())
    ask("Please make the weekend chat quiet", lambda: any(n.startswith("Undo") for n in names()))
    time.sleep(2)
    say("muted:", row(), spoken[-1][3])
    shot("muted")
    ai(False)
    time.sleep(4)
    undo = [b for b in parts(control_type="Button") if b.is_visible() and (b.element_info.name or "").startswith("Undo")]
    say("Undo is there:", [b.element_info.name for b in undo])
    undo[-1].click_input()
    time.sleep(3)
    say("after Undo:", row())
    shot("undone")


for line in spoken:
    say("asked of the service:", line)
say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(1 if failed else 0)
