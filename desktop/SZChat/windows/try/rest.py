"""A linked app translated only some of its messages: "Translate the rest" does the others.

rest.py <new installer> <helper> <folder> [scale]"""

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



# The connector of plugins/ can't say an app's own translation yet, so it is put into the record as the protocol has it.
OWN = {"Das Boot fährt morgen um acht ab.": "The boat leaves at eight tomorrow."}
readable = friends_sink.readable_message


def with_own(event):
    said = OWN.get(event.get("text"))
    return readable(dict(event, translation={"language": "en", "text": said}) if said else event)


friends_sink.readable_message = with_own


@step("some of it")
def _():
    time.sleep(6)
    screen.chat(TITLES["room"])
    for text in OWN:
        tell(text)
    tell("Der Schlüssel liegt unter der blauen Matte.")
    say("the app's own:", until(["The boat leaves"], 20))
    say("bar at once:", bar(), [w.element_info.name for w in there("translateOriginal")])
    shot("own")


@step("the rest")
def _():
    limit = time.monotonic() + 90
    while time.monotonic() < limit and not any("rest" in n for n in bar()):
        time.sleep(1)
    say("bar later:", bar(), [w.element_info.name for w in there("translateOriginal")])
    shot("offered")
    click("translateTurn")
    time.sleep(2)
    shot("question")
    say("asks:", question())
    click("translateOne")
    say("translated:", until(["key is", "key lies", "The key"], 40), "the app's own:", until(["The boat leaves"], 3), "bar:", bar())
    shot("whole")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
