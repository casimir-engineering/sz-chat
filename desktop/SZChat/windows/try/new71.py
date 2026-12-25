"""Bold, struck, code and hidden words: in the chat, in the list, in an answer and in a notification.

new71.py <published installer> <new installer> <helper> <folder>"""

import pathlib
import sys

here = pathlib.Path(__file__)
source = here.with_name("agent.py").read_text(encoding="utf-8")
source = source[:source.index('def speak(asked)')]
exec(compile(source, str(here.with_name("agent.py")), "exec"))
from toast import press

WORDS = "Dinner is **Friday**, not ~~Thursday~~, __really__, run `git pull`, the surprise is ||a boat in the harbour||"


def open_words(where):
    """Wherever the hidden words can be read, also by a screen reader."""
    say(where, "can be read openly at:", [n[:160] for n in names() if "boat" in n], "all:", [n[:160] for n in names() if "Dinner" in n])


@step("in the chat and the list")
def _():
    write(WORDS)
    time.sleep(6)
    shot("chat")
    open_words("before the click:")
    box = [w for w in parts() if (w.element_info.name or "").startswith("Dinner") and w.is_visible() and w.element_info.rectangle.left > screen.window().element_info.rectangle.left + 330][-1].element_info.rectangle
    say("the message:", str(box))
    click("composer")
    paste("My own ||secret|| and **bold**")
    shot("written")
    keyboard.send_keys("{ENTER}")
    time.sleep(3)
    shot("own")
    row = box.top
    from pywinauto import mouse
    for y in range(box.bottom - 10, box.top, -18):
        for x in range(box.left + 12, box.right - 6, 40):
            mouse.click("left", (x, y))
            time.sleep(0.25)
            if any("a boat in the harbour" in n for n in names()):
                break
        else:
            continue
        break
    time.sleep(0.6)
    shot("clicked")
    open_words("after the click:")


@step("in a notification")
def _():
    screen.window().close()
    time.sleep(9)
    write(WORDS.replace("Dinner", "Lunch"))
    toast = screen.toast("Bo Lindgren")
    shot("notification")
    say("notification:", [w.element_info.name for w in toast.descendants(control_type="Text")])
    press(toast, "Move this notification")
    time.sleep(2)
    say("kept:", screen.notices())


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
