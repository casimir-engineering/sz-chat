"""Picking the chats that always notify while a folder is being muted, from the list in its menu.

picked.py <new installer> <helper> <folder> [scale]"""

import os
import pathlib
import subprocess
import sys

if len(sys.argv) > 4:
    os.environ["QT_SCALE_FACTOR"] = sys.argv[4]
sys.argv = [sys.argv[0], sys.argv[1], *sys.argv[1:4]]
source = pathlib.Path(__file__).with_name("translate.py").read_text(encoding="utf-8")
exec(compile(source[source.index("import os"):source.index('@step("menu")')], "translate.py", "exec"))
from pywinauto import Desktop


def everywhere():
    own = screen.window().element_info.process_id
    return [part for top in Desktop(backend="uia").windows(process=own) for part in [top, *top.descendants()]]


def rows():
    edge = screen.window().element_info.rectangle.left
    return [w for w in parts(control_type="Button") if w.is_visible() and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200]


def row(name):
    """The folder's row names the chat in it too."""
    return [w for w in rows() if name in w.element_info.name and (name == "Boats" or "Boats" not in w.element_info.name)]


def menu_of(name):
    row(name)[0].click_input(button="right", coords=(90, 20))
    time.sleep(1)


def always(when):
    """The entry, whether it is ticked, the note, and where both begin."""
    found = [w for w in everywhere() if w.is_visible() and ((w.element_info.name or "") == "Always notify" or (w.element_info.name or "").startswith("Even when"))]
    shot(when.replace(" ", "-"))
    say(when + ":", [(w.element_info.control_type, w.element_info.name, str(w.element_info.rectangle)) for w in found])


def heard(text):
    screen.window().close()
    time.sleep(9)
    write(text)
    time.sleep(6)
    told = [n for n in screen.notices() if text in n]
    start()
    return told


def inside():
    if not row("Bo Lindgren"):
        row("Boats")[0].click_input()
        time.sleep(1.5)


@step("a folder")
def _():
    menu_of("Bo Lindgren")
    always("no folder")
    click(text="Add to folder", kind="MenuItem")
    time.sleep(1)
    typed("Boats")
    time.sleep(0.6)
    click(text="New folder “Boats”")
    time.sleep(2)
    inside()
    menu_of("Bo Lindgren")
    always("folder not muted")
    keyboard.send_keys("{ESC}")
    time.sleep(0.5)


def entry(text):
    next(w for w in everywhere() if w.is_visible() and w.element_info.control_type == "MenuItem" and (w.element_info.name or "").startswith(text)).click_input()
    time.sleep(1)


@step("the list")
def _():
    leave()
    start()
    menu_of("Boats")
    entry("Mute")
    shot("times")
    entry("Chats that always notify")
    shot("list")
    items = [w for w in everywhere() if w.element_info.control_type in ("ListItem", "CheckBox") and "Bo Lindgren" in (w.element_info.name or "")]
    say("in the list:", [(w.element_info.name, w.element_info.control_type) for w in items])
    items[0].click_input(coords=(12, items[0].element_info.rectangle.height() // 2))
    time.sleep(2)
    shot("ticked")
    next(w for w in everywhere() if (w.element_info.automation_id or "").endswith("alwaysDone")).click_input()
    time.sleep(1.5)
    shot("back-at-the-times")
    say("the times are back:", [w.element_info.name for w in everywhere() if w.is_visible() and w.element_info.control_type == "MenuItem"])
    [w for w in everywhere() if w.is_visible() and w.element_info.control_type == "MenuItem" and w.element_info.name == "Always"][-1].click_input()
    time.sleep(2)
    shot("muted")
    say("heard:", heard("Loud harbour"))
    inside()
    menu_of("Bo Lindgren")
    always("afterwards")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
