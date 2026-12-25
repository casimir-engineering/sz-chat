"""The menu "Format" and its keys while writing, and from styled words to a linked chat and back.

format.py <published installer> <new installer> <helper> <folder>"""

import pathlib
import sys

here = pathlib.Path(__file__)
source = here.with_name("agent.py").read_text(encoding="utf-8")
source = source[:source.index('def speak(asked)')]
exec(compile(source, str(here.with_name("agent.py")), "exec"))


def field():
    return value("composer")


def go(name):
    """The tab of that name, at the top."""
    top = screen.window().element_info.rectangle.top
    found = [w for w in parts() if (w.element_info.name or "").split(",")[0].startswith(name) and w.is_visible()
             and w.element_info.rectangle.width() < 260 and w.element_info.rectangle.top - top < 260
             and w.element_info.control_type in ("Button", "TabItem", "RadioButton", "CheckBox")]
    say("tab", name, [(w.element_info.control_type, w.element_info.name) for w in found][:3])
    found[0].click_input()
    time.sleep(1)


def fresh(text, left, right):
    """The text in the field, with what lies between two places chosen."""
    click("composer")
    keyboard.send_keys("^a{DEL}")
    paste(text)
    keyboard.send_keys("^{HOME}" + ("{RIGHT %d}" % left if left else "") + "+{RIGHT %d}" % (right - left))
    time.sleep(0.3)


@step("the keys")
def _():
    screen.chat("Bo Lindgren")
    text = "Dinner is Friday at eight"
    for keys, sign in (("^b", "**"), ("^i", "__"), ("^+x", "~~"), ("^+m", "`")):
        fresh(text, 10, 16)
        keyboard.send_keys(keys)
        time.sleep(0.4)
        first = field()
        shot("key")
        keyboard.send_keys(keys)
        time.sleep(0.4)
        again = field()
        keyboard.send_keys("^z")
        time.sleep(0.4)
        undone = field()
        want = f"Dinner is {sign}Friday{sign} at eight"
        say(keys, "good" if (first, again, undone) == (want, text, want) else "BAD", repr(first), "again:", repr(again), "undone:", repr(undone))
    fresh(text, 0, 25)
    keyboard.send_keys("{RIGHT}^b")
    say("nothing chosen, field stays:", field() == text)


@step("the menu")
def _():
    from pywinauto import Desktop
    fresh("Dinner is Friday at eight", 0, 25)
    box = find("composer").element_info.rectangle
    from pywinauto import mouse
    mouse.click("right", (box.left + 60, (box.top + box.bottom) // 2))
    time.sleep(0.8)
    shot("menu")
    own = screen.window().element_info.process_id
    items = lambda: [w for top in Desktop(backend="uia").windows(process=own) for w in [top, *top.descendants()] if w.element_info.control_type == "MenuItem" and w.is_visible()]
    say("menu:", [w.element_info.name for w in items()])
    [w for w in items() if w.element_info.name == "Format"][-1].click_input()
    time.sleep(0.8)
    shot("format")
    say("in it:", [w.element_info.name for w in items()])
    [w for w in items() if w.element_info.name.startswith("Strikethrough")][-1].click_input()
    time.sleep(0.5)
    say("after Strikethrough:", repr(field()))
    keyboard.send_keys("{ENTER}")
    time.sleep(3)
    shot("sent")
    say("arrived at Bo:", [m.get("text") for m in bo.views[seen]["messages"]][-1:] if "seen" in globals() and isinstance(seen, int) else "see the picture")


@step("to a linked chat and back")
def _():
    paste("A **bold** draft with `code`")
    time.sleep(0.5)
    shot("draft")
    work_ = pathlib.Path(sys.argv[4]).resolve() / "linked"
    work_.mkdir(parents=True, exist_ok=True)
    kept, sys.argv = sys.argv, ["linked.py", sys.argv[3], str(work_)]
    linked = here.with_name("linked.py").read_text(encoding="utf-8")
    exec(compile(linked[:linked.index('screen.chat("Weekend')], str(here.with_name("linked.py")), "exec"), {"__name__": "linked", "__file__": str(here.with_name("linked.py"))})
    sys.argv = kept
    time.sleep(3)
    for turn in range(3):
        if turn:
            go("Example Chat")
        screen.chat("Weekend")
        time.sleep(1)
        paste(f"Plain **here** {turn}")
        time.sleep(0.6)
        if not turn:
            shot("linked")
        say(turn, "linked:", repr(field()))
        keyboard.send_keys("^a{DEL}")
        go("Chats")
        screen.chat("Bo Lindgren")
        time.sleep(1)
        say(turn, "back:", repr(field()), "still open:", bool(screen.windows()))
    shot("back")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
