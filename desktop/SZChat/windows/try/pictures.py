"""A short click on a picture opens it and never the menu: one that came, one of my own, one that isn't here in full.

pictures.py <new installer> <helper> <folder>"""

import dataclasses
import pathlib

source = pathlib.Path(__file__).with_name("apps.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("the menu of the tab")')], "apps.py", "exec"))


def key(item):
    return (item.element_info.automation_id or "").split(".")[-1]


def photo(name, color):
    path = work / name
    Image.effect_noise((1400, 900), 60).convert("RGB").save(path) if color is None else Image.new("RGB", (1400, 900), color).save(path)
    return path


def publish(event, path, mine=False, small=False):
    media = Media.of(path)
    if small:
        media = dataclasses.replace(media, on_tap=True)
    app.publish("room", event, thread="Weekend 周末", sender="Me" if mine else "Mei", sender_id="me" if mine else "mei", from_me=mine, group=True,
                can_reply=True, media=media, message_timestamp_ms=int(time.time() * 1000))


def handle(action):
    say("asked for:", action.kind, getattr(action, "part", ""))
    if action.kind == "fetch":
        app.give(action, pathlib.Path(action.media.ref).read_bytes())


threading.Thread(target=app.serve, args=(handle,), daemon=True).start()


def pictures():
    """The pictures in the chat, by their size on the screen."""
    edge = screen.window().element_info.rectangle.left
    return [w for w in parts(control_type="Button") if w.is_visible() and w.element_info.rectangle.left > edge + 330
            and w.element_info.rectangle.width() > 150 and w.element_info.rectangle.height() > 100]


def tap(what):
    found = pictures()
    say(what, "pictures:", [(w.element_info.name, str(w.element_info.rectangle)) for w in found])
    before = {w.window_text() for w in screen.windows()}
    found[-1].click_input()
    for wait in (0.7, 2.5, 8):
        time.sleep(wait)
        opened = [w for w in screen.windows() if w.window_text() not in before] + [w for w in parts() if key(w) == "filePreview"]
        menu = [w.element_info.name for w in parts(control_type="MenuItem") if w.element_info.name != "System"]
        if opened or menu:
            break
    shot(what.replace(" ", "-"))
    say(what, "OPENED" if opened else "NOT OPENED", "MENU " + str(menu) if menu else "no menu")
    if opened or menu:
        keyboard.send_keys("{ESC}")
        time.sleep(1.5)
    return bool(opened)


@step("one that came")
def _():
    screen.chat("Weekend 周末")
    publish("p1", photo("harbour.png", (40, 120, 160)))
    time.sleep(8)
    tap("came")


@step("my own from my phone")
def _():
    publish("p2", photo("own.png", (160, 90, 40)), mine=True)
    time.sleep(8)
    tap("own")


@step("my own not here in full")
def _():
    publish("p3", photo("small.jpg", None), mine=True, small=True)
    time.sleep(6)
    shot("own-small-before")
    if not tap("own-small"):
        time.sleep(5)
        tap("own-small-second-click")


@step("one that came, not here in full")
def _():
    publish("p4", photo("large.jpg", None), small=True)
    time.sleep(6)
    if not tap("came-small"):
        time.sleep(5)
        tap("came-small-second-click")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
