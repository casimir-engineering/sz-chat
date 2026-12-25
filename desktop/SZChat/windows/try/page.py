"""The page "Chat folders": sorting and nesting by dragging with a real mouse, keys, Undo, the menu, and names covered in feedback.

page.py <published installer> <new installer> <helper> <folder>"""

import pathlib
import sys

here = pathlib.Path(__file__)
source = here.with_name("agent.py").read_text(encoding="utf-8")
source = source[:source.index('def speak(asked)')]
exec(compile(source, str(here.with_name("agent.py")), "exec"))
from pywinauto import mouse

screen.PAGE.append(True)


def lines():
    """The rows of the page from top to bottom: name, level, and where."""
    found = []
    for w in parts():
        name = (w.element_info.automation_id or "").split(".")[-1]
        if name.startswith("folder-") and "folderTree" in (w.element_info.automation_id or "") and w.is_visible():
            found.append((w.element_info.rectangle.top, w.element_info.name, w.element_info.rectangle))
    return sorted(found, key=lambda one: one[0])


def order():
    return [f"{'>' * (int(n.split('level ')[1].split(',')[0]) - 1) if 'level ' in n else '?'}{n.split(',')[0]}" for _, n, _ in lines()]


def box(name):
    return next(b for _, n, b in lines() if n.split(",")[0] == name)


def point(name, part=0.5, aside=0):
    b = box(name)
    return b.left + 120 + aside, int(b.top + (b.bottom - b.top) * part)


def pull(name, to, stay=0.4, picture=None, before=None):
    """Presses on a row, goes there in small steps, and lets go."""
    x, y = point(name)
    mouse.press(coords=(x, y))
    for n in range(1, 16):
        mouse.move(coords=(x + (to[0] - x) * n // 15, y + (to[1] - y) * n // 15))
        time.sleep(0.03)
    time.sleep(stay)
    if picture:
        shot(picture)
    if before:
        before()
    mouse.release(coords=to)
    time.sleep(1)


def told():
    return [w.element_info.name for w in parts() if (w.element_info.automation_id or "").split(".")[-1] == "folderNotice" and w.is_visible()]


def open_page():
    click("manageFolders")
    time.sleep(1.2)


def make(name):
    click("newFolder")
    time.sleep(0.8)
    click("folderName")
    typed(name)
    time.sleep(0.2)
    click("saveFolder")
    time.sleep(1)


@step("five folders")
def _():
    open_page()
    shot("empty")
    for name in ("Work", "Suppliers", "Trips", "Family", "Harbour"):
        make(name)
        if not lines():
            shot("after-one")
            open_page()
    say("page:", order())
    say("read as:", [n for _, n, _ in lines()][:2])
    shot("five")


@step("between two, into one, sideways")
def _():
    pull("Harbour", point("Suppliers", 0.08), picture="between")
    say("Harbour before Suppliers:", order(), told())
    pull("Trips", point("Work", 0.5), picture="into")
    say("Trips into Work:", order(), told())
    shot("nested")
    at = point("Harbour", 0.5)
    pull("Harbour", (at[0] + 30, at[1]), picture="sideways")
    say("Harbour one level in, in its place:", order(), told())
    at = point("Harbour", 0.5)
    pull("Harbour", (at[0] - 30, at[1]))
    say("and out again:", order(), told())


@step("Esc while dragging")
def _():
    before_ = order()
    pull("Family", point("Work", 0.05), before=lambda: (keyboard.send_keys("{ESC}"), time.sleep(0.5), shot("esc")))
    say("page open:", bool(lines()), "unchanged:", order() == before_)


@step("keys")
def _():
    mouse.click("left", point("Suppliers"))
    time.sleep(0.3)
    for keys, what in (("%{DOWN}", "Alt down"), ("%{UP}", "Alt up"), ("%{RIGHT}", "Alt right"), ("%{LEFT}", "Alt left"), ("^z", "Ctrl+Z")):
        keyboard.send_keys(keys)
        time.sleep(1.2)
        say(what, order(), told())
    shot("keys")
    keyboard.send_keys("{UP}")
    time.sleep(0.3)
    say("page open:", bool(lines()), "a menu open:", bool(parts(control_type="MenuItem")) and [w.element_info.name for w in parts(control_type="MenuItem")])


@step("right click")
def _():
    mouse.click("right", point("Work"))
    time.sleep(0.8)
    shot("menu")
    from pywinauto import Desktop
    own = screen.window().element_info.process_id
    say("menu:", [w.element_info.name for top in Desktop(backend="uia").windows(process=own) for w in [top, *top.descendants(control_type="MenuItem")] if w.element_info.control_type == "MenuItem" and w.is_visible()])
    keyboard.send_keys("{ESC}")
    time.sleep(0.5)
    say("page open:", bool(lines()))


@step("move, close, Undo in the main window")
def _():
    before_ = order()
    pull("Family", point("Work", 0.05), stay=0.2)
    after = order()
    keyboard.send_keys("{ESC}")
    time.sleep(0.8)
    say("closed:", not lines(), "main window says:", [n for n in names() if any(k in n for k in ("Moved", "Order changed", "Undo"))])
    shot("closed")
    click("noticeAction")
    time.sleep(1.5)
    open_page()
    say("moved:", after, "undone:", order() == before_, order())


@step("many, and the edge")
def _():
    for n in range(1, 13):
        make(f"Place {n}")
    say("page:", order())
    shot("many")
    area = next(w for w in parts() if (w.element_info.automation_id or "").split(".")[-1] == "folderArea").element_info.rectangle
    mouse.scroll(coords=(area.left + 100, area.top + 100), wheel_dist=40)
    time.sleep(0.6)
    first = order()[0].strip(">")
    pull(first, (area.left + 140, area.bottom - 10), stay=4, picture="edge")
    say("first one to the end by holding at the edge:", order()[-3:], told())
    shot("edge-after")


@step("feedback with a picture")
def _():
    say("buttons here:", [(w.element_info.automation_id or "").split(".")[-1] for w in parts(control_type="Button") if w.is_visible() and "folder-" not in (w.element_info.automation_id or "")][-12:])
    buttons = [w for w in parts(control_type="Button") if w.is_visible() and "eedback" in ((w.element_info.name or "") + (w.element_info.automation_id or ""))]
    say("feedback:", [(w.element_info.name, str(w.element_info.rectangle)) for w in buttons])
    # The one at the bottom belongs to the page, the other to the window behind it.
    max(buttons, key=lambda w: w.element_info.rectangle.top).click_input()
    time.sleep(2)
    shot("feedback")
    say("feedback asks:", [w.element_info.name for w in parts() if w.is_visible() and w.element_info.control_type in ("Button", "CheckBox", "Edit")][-14:])


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
