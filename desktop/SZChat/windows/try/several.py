"""What came with 57: choosing several chats or folders to do one thing with them, and dragging pinned ones.

several.py <published installer> <new installer> <helper> <folder>"""

import pathlib

source = pathlib.Path(__file__).with_name("folders.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("add to a new folder")')], "folders.py", "exec"))
from pywinauto.keyboard import send_keys



def lines():
    """A row is a button, and a check box while several are being chosen."""
    edge = screen.window().element_info.rectangle.left
    found = {}
    for w in parts():
        box = w.element_info.rectangle
        if w.element_info.control_type in ("Button", "CheckBox") and w.is_visible() and 0 <= box.left - edge < 60 and box.width() > 200:
            found[box.top] = (w.element_info.name or "", box)
    return [found[top] for top in sorted(found)]


def rows():
    return [name for name, box in lines()]


def place(name):
    for text, box in lines():
        if name in text:
            return box
    raise TimeoutError(name)


def on_row(name, button="right"):
    box = place(name)
    mouse.click(button, (box.left + 90, (box.top + box.bottom) // 2))
    time.sleep(0.8)


PEOPLE = ("Bo Lindgren", "Cy Morgan", "Dora Quist")
ACTIONS = ("folderChosen", "pinChosen", "muteChosen", "readChosen", "archiveChosen", "deleteChosen")


def ctrl(name):
    send_keys("{VK_CONTROL down}")
    try:
        on_row(name, "left")
    finally:
        send_keys("{VK_CONTROL up}")


def bar():
    count = there("chosenCount")
    return [count[0].element_info.name if count else "no bar"] + [there(a)[0].element_info.name for a in ACTIONS if there(a)]


def drag(name, onto, drop=True):
    a, b = place(name), place(onto)
    x, y, to = a.left + 120, (a.top + a.bottom) // 2, (b.top + b.bottom) // 2
    mouse.move((x, y))
    mouse.press("left", (x, y))
    for i in range(1, 25):
        mouse.move((x, y + (to - y) * i // 24))
        time.sleep(0.02)
    time.sleep(0.4)
    shot("dragging")
    if drop:
        mouse.release("left", (x, to))
        time.sleep(1.2)


def told():
    return [n for n in names() if any(k in n for k in ("archived", "deleted", "Added to", "Folders changed", "Couldn"))]


@step("choose by Ctrl-click and by the menu")
def _():
    say("list:", rows())
    ctrl("Bo Lindgren")
    say("one:", bar())
    on_row("Cy Morgan", "left")
    say("a plain click chooses too:", bar())
    shot("two")
    on_row("Cy Morgan")
    say("menu:", [w.element_info.name for w in parts(control_type="MenuItem") if w.is_visible()])
    shot("menu")
    send_keys("{ESC}")
    time.sleep(0.5)
    say("after Esc in the menu:", bar())
    send_keys("{ESC}")
    time.sleep(0.6)
    say("after one more Esc:", bar())
    on_row("Dora Quist")
    click(text="Select", kind="MenuItem")
    time.sleep(0.6)
    say("from the menu:", bar())
    click("stopChoosing")
    time.sleep(0.6)
    say("after Cancel:", bar())


@step("pin, mute, read")
def _():
    ctrl(PEOPLE[0])
    for name in PEOPLE[1:]:
        on_row(name, "left")
    click("pinChosen")
    time.sleep(1)
    say("pinned:", rows(), bar())
    ctrl("Bo Lindgren")
    on_row("Cy Morgan", "left")
    click("muteChosen")
    time.sleep(1)
    shot("pinned-muted")
    ctrl("Bo Lindgren")
    on_row("Cy Morgan", "left")
    say("both muted:", bar())
    click("muteChosen")
    time.sleep(0.8)
    screen.chat("Dora Quist")
    tell("Bo Lindgren", "One")
    tell("Cy Morgan", "Two")
    say("unread:", rows())
    ctrl("Bo Lindgren")
    on_row("Cy Morgan", "left")
    say("with unread ones:", bar())
    click("readChosen")
    time.sleep(1.5)
    say("read:", rows(), "notifications left:", screen.notices())


@step("drag the pinned ones")
def _():
    before = rows()
    say("before:", before)
    drag("Dora Quist" if "Dora" in before[-1] else before[-1].split(",")[0], before[0].split(",")[0])
    after = rows()
    say("after:", after)
    shot("dropped")
    leave()
    start()
    time.sleep(2)
    say("after a start:", rows(), "the same:", [r.split(",")[0] for r in rows()] == [r.split(",")[0] for r in after])


@step("folder for several, Undo")
def _():
    ctrl("Bo Lindgren")
    on_row("Cy Morgan", "left")
    click("folderChosen")
    time.sleep(1)
    typed("Work")
    time.sleep(0.6)
    shot("folder")
    click(text="New folder “Work”")
    time.sleep(1.5)
    say("main list:", rows(), bar())
    on_row("Work", "left")
    time.sleep(1)
    say("in Work:", rows())
    ctrl("Bo Lindgren")
    say("in a folder:", bar())
    click("stopChoosing")
    on_row("Work", "left")
    time.sleep(1)


@step("archive, Undo; delete")
def _():
    on_row("Work", "left")
    time.sleep(1)
    ctrl("Bo Lindgren")
    on_row("Cy Morgan", "left")
    click("archiveChosen")
    time.sleep(1)
    say("told:", told(), rows())
    click("noticeAction")
    time.sleep(1.2)
    say("after Undo:", rows())
    ctrl("Bo Lindgren")
    on_row("Cy Morgan", "left")
    click("deleteChosen")
    time.sleep(1)
    say("question:", [n for n in names() if n.startswith("Delete 2") or "The messages are" in n])
    shot("delete-asked")
    [b for b in parts(control_type="Button") if b.element_info.name == "Delete" and "deleteChosen" not in (b.element_info.automation_id or "")][0].click_input()
    time.sleep(2)
    say("deleted:", rows(), bar(), told())
    shot("deleted")
    tell("Bo Lindgren", "Back again")
    time.sleep(1)
    say("Bo writes again:", rows())
    shot("back")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
