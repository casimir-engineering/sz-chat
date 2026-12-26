"""A chat that notifies while its folder is muted: the entry in its menu with the note below it, its page, and what is heard.

always.py <new installer> <helper> <folder> [scale]"""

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


def menu_of(name):
    next(w for w in rows() if w.element_info.name.startswith(name)).click_input(button="right", coords=(90, 20))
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
    if not [r for r in rows() if r.element_info.name.startswith("Bo Lindgren")]:
        next(w for w in rows() if w.element_info.name.startswith("Boats")).click_input()
        time.sleep(1.5)


@step("in no folder")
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


@step("in a muted folder")
def _():
    leave()
    start()
    menu_of("Boats")
    click(text="Mute", kind="MenuItem")
    time.sleep(0.8)
    shot("mute-folder")
    click(text="Always", kind="MenuItem")
    time.sleep(2)
    inside()
    menu_of("Bo Lindgren")
    always("muted, not set")
    click(text="Always notify")
    time.sleep(2)
    menu_of("Bo Lindgren")
    always("muted, set")
    keyboard.send_keys("{ESC}")
    say("heard with it:", heard("Loud harbour"))
    inside()
    menu_of("Bo Lindgren")
    click(text="Always notify")
    time.sleep(2)
    say("heard without it:", heard("Quiet harbour"))


@step("on its page")
def _():
    inside()
    next(w for w in rows() if w.element_info.name.startswith("Bo Lindgren")).click_input(coords=(90, 20))
    time.sleep(1)
    click("title")
    time.sleep(2)
    shot("page")
    say("page:", [(w.element_info.name, w.element_info.control_type) for w in there("infoAlways") + there("infoAlwaysNote")], "compare offered:", bool(there("checkCompare")))
    click("infoAlways")
    time.sleep(2)
    shot("page-set")
    say("ticked:", [w.iface_toggle.CurrentToggleState for w in there("infoAlways")])


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
