"""Which windows open when they are asked for, one after the other.

closed.py <published installer> <new installer> <helper> <folder>"""

import json
import pathlib

here = pathlib.Path(__file__)
source = here.with_name("agent.py").read_text(encoding="utf-8")
source = source[:source.index('def speak(asked)')]
exec(compile(source, str(here.with_name("agent.py")), "exec"))
from pywinauto import Desktop


def look(when):
    time.sleep(1.5)
    shot(when)
    pid = screen.window().element_info.process_id
    all_of_it = [(w.window_text(), w.class_name(), w.is_visible(), w.is_enabled(), str(w.rectangle())) for w in Desktop(backend="win32").windows(process=pid, visible_only=False, enabled_only=False, top_level_only=True)]
    say(when, all_of_it)
    say(when, [w.element_info.automation_id.split(".")[-1] for w in parts(control_type="Button") if w.is_visible() and "icture" in (w.element_info.automation_id or "")])


def away(times=1):
    for _ in range(times):
        keyboard.send_keys("{ESC}")
        time.sleep(0.8)


def menu_of(name):
    edge = screen.window().element_info.rectangle.left
    row = [w for w in parts(control_type="Button") if name in (w.element_info.name or "") and w.is_visible() and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200][0]
    row.click_input(button="right", coords=(90, 20))
    time.sleep(1)


@step("one after the other")
def _():
    look("start")
    menu_of("Bo Lindgren")
    shot("menu")
    click(text="Add to folder", kind="MenuItem")
    look("add-to-folder")
    away()
    click("manageFolders")
    look("folders")
    away()
    click("menu")
    time.sleep(2)
    look("profile")
    click("changeOwnPicture")
    look("change-picture")
    click("ownPicture")
    look("own-picture")
    click("devices")
    look("devices")
    away()


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
