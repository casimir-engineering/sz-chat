"""Repaired in 59: the right button while a pinned chat is dragged, and "Save as…" for a name Windows doesn't take.

held.py <published installer> <new installer> <helper> <folder>"""

import pathlib

source = pathlib.Path(__file__).with_name("several.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("choose by Ctrl-click and by the menu")')], "several.py", "exec"))


@step("right button during a drag")
def _():
    ctrl(PEOPLE[0])
    for name in PEOPLE[1:]:
        on_row(name, "left")
    click("pinChosen")
    time.sleep(1)
    before = rows()
    say("pinned:", before)
    first, last = (before[i].split(",")[0] for i in (0, -1))
    a, b = place(last), place(first)
    x, y, to = a.left + 120, (a.top + a.bottom) // 2, (b.top + b.bottom) // 2
    mouse.move((x, y))
    mouse.press("left", (x, y))
    for i in range(1, 25):
        mouse.move((x, y + (to - y) * i // 24))
        time.sleep(0.02)
    mouse.press("right", (x, to))
    time.sleep(0.15)
    mouse.release("right", (x, to))
    time.sleep(0.8)
    say("menu open during the drag:", [w.element_info.name for w in parts(control_type="MenuItem") if w.is_visible()])
    shot("right-in-drag")
    mouse.release("left", (x, to))
    time.sleep(1.5)
    say("menu open after it:", [w.element_info.name for w in parts(control_type="MenuItem") if w.is_visible()])
    say("order:", rows())
    tell("Bo Lindgren", "Do you see this in the list")
    time.sleep(3)
    say("the list shows what came:", any("Do you see this" in r for r in rows()), rows())
    shot("after-drag")
    send_keys("{ESC}")
    time.sleep(0.6)
    on_row(first)
    say("the menu of a row still opens:", [w.element_info.name for w in parts(control_type="MenuItem") if w.is_visible()])
    send_keys("{ESC}")
    time.sleep(0.6)


@step("save a file with a name Windows refuses")
def _():
    screen.chat("Bo Lindgren")
    real = work / "question.bin"
    real.write_bytes(secrets.token_bytes(70_000))
    peer, key = chat_of["Bo Lindgren"]
    peer.ask("send_message", conversation_id=key, client_token=secrets.token_hex(16), text="", attachments=[{"path": str(real), "display_name": "Who comes?.pdf"}])
    find(text="Who comes?.pdf", seconds=60)
    time.sleep(2)
    for _ in range(2):
        ask = [b for b in parts(control_type="Button") if b.is_visible() and b.element_info.name == "Accept"]
        if ask:
            ask[-1].click_input()
            time.sleep(2)
    say("saved:", until(["Saved to"], 40))
    [w for w in parts(control_type="Text") if "Who comes" in (w.element_info.name or "") and w.is_visible()][-1].click_input(button="right")
    time.sleep(1)
    click(text="Save as…", kind="MenuItem")
    time.sleep(3)
    shot("save-as")
    from pywinauto import Desktop
    asks = [w for w in Desktop(backend="win32").windows() if w.class_name() == "#32770" and w.is_visible()]
    say("dialog:", [w.window_text() for w in asks], "suggests:", [c.window_text() for w in asks for c in w.descendants(class_name="Edit")])
    folder = work / "kept"
    folder.mkdir(exist_ok=True)
    before = {f for f in pathlib.Path.home().joinpath("Downloads").iterdir()}
    send_keys("{ENTER}")
    time.sleep(2)
    shot("saved-as")
    asks = [w for w in Desktop(backend="win32").windows() if w.class_name() == "#32770" and w.is_visible()]
    say("still asks:", [w.window_text() for w in asks], [n for n in names() if n in ("Saved", "Couldn’t save this file.")])
    for _ in range(3):
        send_keys("{ESC}")
        time.sleep(0.5)
    say("in Downloads:", sorted(f.name for f in pathlib.Path.home().joinpath("Downloads").iterdir() if f.is_file() and f.read_bytes() == real.read_bytes()))


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
