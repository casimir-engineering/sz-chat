"""The open list of countries in dark and light colors.

land.py <new installer> <helper> <folder>"""

import os
import pathlib

source = pathlib.Path(__file__).with_name("add.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("somebody found and asked")')], "add.py", "exec"))


def night():
    click("closeReach")
    time.sleep(1)
    press("menu")
    time.sleep(1)
    click("night")
    time.sleep(1)
    keyboard.send_keys("{ESC}")
    time.sleep(1)
    click("contactsNew")
    find("reachValue")


def countries(name):
    click("reachBy-phone")
    click("reachLand")
    time.sleep(1)
    shot(name)
    rows = [w.element_info for w in parts(control_type="ListItem") if w.is_visible() and "+" in (w.element_info.name or "")]
    say(name, "rows:", len(rows), [r.name for r in rows[:4]])
    colors = ImageGrab.grab().convert("RGB").crop((rows[1].rectangle.left, rows[1].rectangle.top, rows[1].rectangle.right, rows[1].rectangle.bottom)).getcolors(1 << 20)
    say(name, "most of a row:", sorted(colors, reverse=True)[:3])
    keyboard.send_keys("{ESC}")
    time.sleep(1)


from PIL import ImageGrab
from screen import press


@step("the lists")
def _():
    countries("first")
    night()
    countries("other-colors")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(1 if failed else 0)
