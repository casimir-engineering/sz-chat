"""What came with 67: muting a folder, the row on the Profile page with one's own code, colored words in the list of a
search. Stickers are in stick.py.

new67.py <published installer> <new installer> <helper> <folder>"""

import json
import pathlib

here = pathlib.Path(__file__)
source = here.with_name("agent.py").read_text(encoding="utf-8")
source = source[:source.index('def speak(asked)')].replace('"translate.py", "exec"', '"translate.py", "exec"').replace(
    """source[:source.index('@step("menu")')]""", """source[:source.index('@step("menu")')].replace('Peer(helper, work, "bo")', 'Peer(helper, work, "bo", ["files.auto"])')""")
exec(compile(source, str(here.with_name("agent.py")), "exec"))


def rows():
    edge = screen.window().element_info.rectangle.left
    return [w.element_info.name for w in parts(control_type="Button") if w.is_visible() and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200]


def menu_of(name):
    edge = screen.window().element_info.rectangle.left
    row = [w for w in parts(control_type="Button") if name in (w.element_info.name or "") and w.is_visible() and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200][0]
    row.click_input(button="right", coords=(90, 20))
    time.sleep(1)


def write(text):
    bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text=text)


def menu_items():
    return [w.element_info.name for w in parts(control_type="MenuItem") if w.is_visible()]


def heard(text):
    write(text)
    time.sleep(6)
    return [n for n in screen.notices() if text in n]


def opened(when):
    click("changeOwnPicture")
    time.sleep(1.5)
    shot("change-picture")
    say(when, "windows:", [(w.window_text(), w.element_info.class_name) for w in screen.windows()], [n for n in names() if n in ("Choose a photo", "Choose an animal", "Choose photo", "Cancel")])
    animal = [w for w in parts() if w.is_visible() and w.element_info.name.startswith("Choose an animal")]
    if animal:
        animal[0].click_input()
        time.sleep(1.5)
        shot("animals")
        keyboard.send_keys("{ESC}")
        time.sleep(0.6)
    keyboard.send_keys("{ESC}")
    time.sleep(0.8)


@step("the row on the Profile page")
def _():
    click("menu")
    time.sleep(2)
    find("showOwnCode")
    shot("profile")
    say("row:", [w.element_info.name for w in there("changeOwnPicture") + there("showOwnCode") + there("editName")])
    opened("first")
    opened("again")
    click("showOwnCode")
    time.sleep(6)
    shot("own-code")
    say("code:", [w.element_info.name for w in there("ownCodePicture") + there("ownCodeWords")], [n for n in names() if "@" in n or "QR code" in n or "scans" in n])
    click("closeOwnCode")
    time.sleep(1)
    opened("after the code")


@step("a folder is muted")
def _():
    menu_of("Bo Lindgren")
    click(text="Add to folder", kind="MenuItem")
    time.sleep(1)
    shot("add-to-folder")
    typed("Boats")
    time.sleep(0.6)
    click(text="New folder “Boats”")
    time.sleep(2)
    say("rows:", rows())
    menu_of("Boats")
    click(text="Mute", kind="MenuItem")
    time.sleep(0.8)
    shot("mute-folder")
    say("choices:", menu_items(), [n for n in names() if "Chats you add" in n or "still notify" in n])
    click(text="Always", kind="MenuItem")
    time.sleep(2)
    shot("folder-muted")
    say("rows:", rows())
    screen.window().close()
    time.sleep(9)
    say("heard while the folder is muted:", heard("Quiet harbour"))
    start()


@step("one chat of it notifies all the same")
def _():
    time.sleep(2)
    if not [r for r in rows() if "Bo Lindgren" in r]:
        [w for w in parts(control_type="Button") if "Boats" in (w.element_info.name or "") and w.is_visible()][0].click_input()
        time.sleep(1.5)
    say("in the folder:", rows())
    menu_of("Bo Lindgren")
    say("menu:", menu_items())
    shot("chat-menu")
    click(text="Unmute", kind="MenuItem")
    time.sleep(1)
    say("told:", [n for n in names() if "now notifies" in n])
    shot("notifies")
    screen.window().close()
    time.sleep(9)
    say("heard:", heard("Loud harbour"))
    start()
    keyboard.send_keys("{ESC}")
    time.sleep(1)


@step("searched words in the list")
def _():
    click("search")
    typed("harbour")
    time.sleep(3)
    shot("search")
    click(text="Search all messages")
    time.sleep(3)
    shot("search-all")
    keyboard.send_keys("{ESC}")


@step("a friend takes another name")
def _():
    keyboard.send_keys("{ESC}")
    time.sleep(1)
    if not [r for r in rows() if "Bo Lindgren" in r]:
        [w for w in parts(control_type="Button") if "Boats" in (w.element_info.name or "") and w.is_visible()][0].click_input()
        time.sleep(1.5)
    screen.chat("Bo Lindgren")
    time.sleep(1)
    shot("before-name")
    bo.ask("set_name", name="Bea Lind")
    time.sleep(5)
    shot("after-name")
    click("composer")
    typed("x")
    keyboard.send_keys("{BACKSPACE}")
    time.sleep(1)
    shot("after-typing")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
