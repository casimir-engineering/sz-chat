"""One question before the chats of a linked app are translated: who gets the words, all its chats or only this one.
Then the next chats, stopping again, the switch in a chat's details, and a friend's chat.

ask.py <new installer> <helper> <folder> [scale]"""

import os
import pathlib
import subprocess
import sys

scale = sys.argv[4] if len(sys.argv) > 4 else ""
if scale:
    # Larger letters, on a screen as large as a notebook's.
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-DisplayResolution -Width 1920 -Height 1080 -Force"])
    os.environ["QT_SCALE_FACTOR"] = scale
source = pathlib.Path(__file__).with_name("apps.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("the menu of the tab")')], "apps.py", "exec"))

TITLES = {"room": "Weekend 周末", "second": "Harbour crew", "third": "New neighbours", "fourth": "Garden club"}


def key(item):
    return (item.element_info.automation_id or "").split(".")[-1]


def there(name):
    return [w for w in parts() if key(w) == name and w.is_visible()]


def question():
    """What the question says, and whether every line of it is inside its window and as high as it needs."""
    boxes = [w for w in parts() if key(w) == "translateQuestion"] or [w for w in screen.windows() if "Translate to" in w.window_text()]
    if not boxes:
        return None
    area = boxes[0].element_info.rectangle
    found = []
    for w in boxes[0].descendants():
        info = w.element_info
        if info.control_type in ("Text", "Button", "RadioButton") and w.is_visible() and info.name:
            r = info.rectangle
            inside = r.left >= area.left and r.right <= area.right and r.top >= area.top and r.bottom <= area.bottom
            found.append((info.name, f"{r.width()}x{r.height()}", "inside" if inside else "CUT OFF"))
    return found


def bar():
    return [w.element_info.name for w in there("translateTurn")]


def open_with(thread, text):
    if thread != "room":
        app.thread(thread, title=TITLES[thread], group=True, can_reply=True, features=("photo", "quote", "react"))
    tell(text, thread, TITLES[thread])
    time.sleep(3)
    screen.chat(TITLES[thread])
    time.sleep(3)


@step("the first click, taken back")
def _():
    time.sleep(6)
    screen.chat(TITLES["room"])
    tell("Der Schlüssel liegt unter der blauen Matte.")
    time.sleep(3)
    shot("before")
    say("bar:", bar())
    click("translateTurn")
    time.sleep(2)
    shot("question")
    say("asks:", question())
    click("translateCancel")
    time.sleep(1)
    say("after Cancel:", bar(), "question gone:", question() is None)


def box():
    """The switch under Linked apps, in the menu."""
    screen.press("menu")
    time.sleep(0.8)
    click("menuApps")
    time.sleep(1.2)
    return [w for w in parts(control_type="CheckBox") if key(w).startswith("translateApp-")][0]


def there_or_open():
    """The box again: the page may still be open under the question, or has closed."""
    boxes = [w for w in parts(control_type="CheckBox") if key(w).startswith("translateApp-") and w.is_visible()]
    return boxes[0] if boxes else box()


def close_apps():
    for _ in range(2):
        if any(key(w).startswith("translateApp-") and w.is_visible() for w in parts(control_type="CheckBox")):
            keyboard.send_keys("{ESC}")
            time.sleep(0.8)


def tick(name):
    ticked = box()
    shot(name)
    say(name, "before:", ticked.get_toggle_state())
    ticked.click_input()
    time.sleep(2)
    shot(name + "-ticked")
    say(name, "asks:", question(), "says:", [n for n in names() if "now appears" in n])


@step("under Linked apps, before anything was chosen")
def _():
    tick("apps-first")
    click("translateCancel")
    time.sleep(1)
    say("question gone:", question() is None, "bar:", bar())
    say("after Cancel the box is", there_or_open().get_toggle_state())
    shot("apps-cancelled")
    close_apps()


@step("only this chat")
def _():
    click("translateTurn")
    time.sleep(1.5)
    click("translateOne")
    say("translated:", until(["key is", "key lies", "The key"], 40), "bar:", bar())
    shot("one")


@step("the next chat, without a question")
def _():
    open_with("second", "Das Schiff kommt am Freitag an.")
    say("bar:", bar())
    click("translateTurn")
    time.sleep(1.5)
    shot("next")
    say("asks:", question())
    say("translated:", until(["ship", "Friday"], 40), "bar:", bar())


@step("all its chats")
def _():
    click("translateMore")
    time.sleep(1)
    shot("more")
    say("menu:", [w.element_info.name for w in parts(control_type="MenuItem") if w.element_info.name != "System"])
    click(text="Translate all Example Chat chats", kind="MenuItem")
    time.sleep(2)
    shot("all")
    say("asks:", question(), "says:", [n for n in names() if "now appears" in n])
    open_with("third", "Wir haben morgen ein Fest im Garten.")
    say("a new chat, untouched:", until(["party", "festival", "celebration", "tomorrow"], 40), "bar:", bar())
    shot("all-new-chat")


@step("stopping again")
def _():
    click("translateMore")
    time.sleep(1)
    say("menu:", [w.element_info.name for w in parts(control_type="MenuItem") if w.element_info.name != "System"])
    click(text="Stop translating all", kind="MenuItem")
    time.sleep(2)
    open_with("fourth", "Der Hund schläft unter dem alten Baum.")
    say("a chat after it:", watch(["Hund", "dog"], 8), "bar:", bar())
    shot("stopped")


@step("under Linked apps, later")
def _():
    tick("apps-later")
    say("the box is", there_or_open().get_toggle_state())
    close_apps()
    say("a chat after it:", until(["dog"], 40), "bar:", bar())
    tick("apps-off")
    close_apps()
    say("off again:", watch(["Hund", "dog"], 8), "bar:", bar())


@step("the switch in the details")
def _():
    title = [w.element_info.rectangle for w in parts() if TITLES["fourth"] in (w.element_info.name or "") and w.is_visible()]
    say("titles:", [str(r) for r in title])
    infos = [w for w in parts(control_type="Button") if key(w).startswith("info-") and w.is_visible()]
    say("ways in:", [(key(w)[:60], w.element_info.name) for w in infos])
    top = max(title, key=lambda r: r.left)
    screen.mouse.click("left", ((top.left + top.right) // 2, (top.top + top.bottom) // 2))
    time.sleep(2)
    shot("details")
    say("switch:", [(w.element_info.name, w.get_toggle_state()) for w in there("infoTranslate")], [w.element_info.name for w in there("infoTranslateNote")])
    click("infoTranslate")
    time.sleep(2)
    shot("details-on")
    say("asks:", question(), "switch:", [w.get_toggle_state() for w in there("infoTranslate")])
    keyboard.send_keys("{ESC}")
    say("translated:", until(["dog"], 40))


@step("a friend's chat")
def _():
    import secrets
    from peer import Peer
    bo = Peer(helper, work, "bo")
    bo.ask("set_name", name="Bo Lindgren")
    asking = lambda d: [r for r in d.get("rows", []) + d.get("requests", []) for a in r.get("actions", []) if a.get("action") == "accept_request"]
    box = bo.sub("list")
    click("addFriends")
    click("friendsId")
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value $env:CLIP"], env=dict(os.environ, CLIP=bo.friends_id()), check=True)
    keyboard.send_keys("^v{ENTER}")
    chat = asking(bo.wait(box, asking, 120))[-1]["conversation_id"]
    bo.ask("accept_request", conversation_id=chat)
    time.sleep(4)
    click("closeAdd")
    for w in parts(control_type="TabItem"):
        if (w.element_info.name or "").startswith("Friends"):
            w.click_input()
    screen.chat("Bo Lindgren")
    bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="Das Wetter ist heute sehr schön und wir gehen an den Hafen.")
    time.sleep(3)
    say("bar:", bar())
    click("translateTurn")
    time.sleep(1.5)
    shot("friend")
    say("asks:", question(), "translated:", until(["weather"], 40))
    shot("friend-translated")
    bo.stop()


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
