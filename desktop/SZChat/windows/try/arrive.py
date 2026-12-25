"""What came with 59: in a translated chat a message is there translated, also in the list and in the notification.

arrive.py <published installer> <new installer> <helper> <folder>"""

import pathlib

source = pathlib.Path(__file__).with_name("translate.py").read_text(encoding="utf-8")
part = lambda a, b: source[source.index(f'@step("{a}")'):source.index(f'@step("{b}")')]
exec(compile(source[:source.index('@step("menu")')] + part("one message", "a long message, and the chat meanwhile")
             + part("whole chat", "settings of translation"), "translate.py", "exec"))


def watch(look, seconds=14):
    """What stands there from the first moment on, with the time of each change."""
    began, last, story = time.monotonic(), None, []
    while time.monotonic() - began < seconds:
        now = look()
        if now != last:
            story.append((round(time.monotonic() - began, 1), now))
            last = now
        time.sleep(0.15)
    return story


def row():
    edge = screen.window().element_info.rectangle.left
    return [w.element_info.name for w in parts(control_type="Button")
            if "Bo Lindgren" in (w.element_info.name or "") and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200]


def last():
    edge = screen.window().element_info.rectangle.left
    lines = [w for w in parts(control_type="Text") if w.is_visible() and w.element_info.rectangle.left > edge + 330]
    lines = [w for w in lines if any(k in (w.element_info.name or "") for k in ("Schlüssel", "key", "Translat", "message", "Schiff", "ship", "boat"))]
    return [w.element_info.name for w in lines][-3:]


@step("in the open chat")
def _():
    write("Der Schlüssel liegt unter der blauen Matte.")
    time.sleep(0.8)
    shot("just-came")
    say("in the chat:", watch(last))
    shot("in-chat")


@step("in the list and in the notification")
def _():
    keyboard.send_keys("{ESC}")
    time.sleep(1)
    say("before:", row(), screen.notices())
    screen.window().minimize()
    time.sleep(1.5)
    write("Das Schiff kommt am Freitag im Hafen an.")
    began = time.monotonic()
    kept = []
    while time.monotonic() - began < 14:
        now = [n.strip() for n in screen.notices()]
        if now and now != kept:
            kept = now
            say("notification after", round(time.monotonic() - began, 1), "s:", kept)
    shot("notification")
    screen.window().restore()
    time.sleep(1.5)
    say("in the list:", row())
    write("Bitte bring auch den zweiten Schlüssel mit.")
    say("in the list, from the first moment:", watch(row))
    shot("in-list")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
