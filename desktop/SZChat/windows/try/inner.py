"""What came with 56: folders inside folders, and what a download says until it starts.

inner.py <published installer> <new installer> <helper> <folder>"""

import pathlib

source = pathlib.Path(__file__).with_name("folders.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("add to a new folder")')], "folders.py", "exec"))


def told():
    return [n for n in names() if any(k in n for k in ("Added to", "moved to", "deleted", "Couldn", "Try again", "already", "can’t"))]


def listed():
    return [(w.element_info.name or "").replace("\n", " / ") for w in parts(control_type="ListItem") if w.is_visible()]


def into(name, folder):
    on_row(name)
    click(text="Add to folder", kind="MenuItem")
    time.sleep(1)
    typed(folder)
    time.sleep(0.6)
    click(text=f"New folder “{folder}”")
    time.sleep(1.5)


@step("a folder in a folder")
def _():
    into("Bo Lindgren", "Work")
    on_row("Work")
    shot("folder-menu")
    click(text="New folder inside", kind="MenuItem")
    time.sleep(1)
    say("dialog:", [n for n in names() if "goes into" in n])
    click("folderName")
    typed("Suppliers")
    shot("new-inside")
    click("saveFolder")
    time.sleep(1.5)
    say("told:", told(), "main list:", rows())
    on_row("Work", "left")
    time.sleep(1)
    say("in Work:", rows())
    shot("in-work")
    on_row("Suppliers", "left")
    time.sleep(1)
    say("in Suppliers:", rows())
    shot("in-suppliers")
    on_row("Suppliers", "left")
    time.sleep(1)
    say("one step back:", rows())
    on_row("Work", "left")
    time.sleep(1)
    say("back in the main list:", rows())


@step("move, Undo")
def _():
    into("Cy Morgan", "Site")
    on_row("Site")
    click(text="Move…", kind="MenuItem")
    time.sleep(1)
    say("places for Site:", listed())
    shot("move")
    click(text="Work", kind="ListItem")
    time.sleep(0.4)
    shot("move-chosen")
    click("moveHere")
    time.sleep(1)
    say("told:", told(), "main list:", rows())
    shot("moved")
    click("noticeAction")
    time.sleep(1.5)
    say("after Undo:", rows())
    on_row("Work")
    click(text="Move…", kind="MenuItem")
    time.sleep(1)
    say("places for Work, which has Suppliers in it:", listed())
    click(text="Site", kind="ListItem")
    click("moveHere")
    time.sleep(1.5)
    say("told:", told(), "main list:", rows())


@step("unread and search through both")
def _():
    screen.chat("Dora Quist")
    tell("Bo Lindgren", "Unread, two folders down")
    time.sleep(1)
    say("main list:", rows())
    shot("unread-below")
    click("search") if there("search") else screen.press(text="Search chats")
    typed("Suppliers")
    time.sleep(1.5)
    say("search finds:", rows())
    shot("search")
    keyboard.send_keys("^a{DEL}")
    time.sleep(1)


@step("delete the outer one, Undo, close the app")
def _():
    on_row("Site")
    click(text="Delete", kind="MenuItem")
    time.sleep(1)
    say("question:", [n for n in names() if "won’t be" in n or "Delete folder" in n])
    shot("delete-asked")
    [b for b in parts(control_type="Button") if b.element_info.name == "Delete"][-1].click_input()
    time.sleep(0.8)
    say("told:", told(), "main list:", rows())
    shot("deleted")
    click("noticeAction")
    time.sleep(1.5)
    say("after Undo:", rows())
    leave()
    start()
    time.sleep(3)
    say("after the next start:", rows())
    on_row("Site", "left")
    time.sleep(1)
    say("in Site:", rows())
    shot("in-site")
    on_row("Site", "left")


def accept(button):
    """The question that comes first has a button of the same name, and stands before the window behind it."""
    before = len(parts(control_type="Button"))
    button.click_input()
    time.sleep(0.8)
    if len(parts(control_type="Button")) > before:
        click(text="Accept", kind="Button")


@step("Starting…")
def _():
    screen.chat("Dora Quist")
    peer, key = chat_of["Dora Quist"]
    for name in ("one.bin", "two.bin"):
        (work / name).write_bytes(secrets.token_bytes(30_000_000))
        peer.ask("send_message", conversation_id=key, client_token=secrets.token_hex(16), text="", attachments=[{"path": str(work / name), "display_name": name}])
    find(text="two.bin", seconds=60)
    time.sleep(2)
    shot("offered")
    offers = [b for b in parts(control_type="Button") if b.is_visible() and (b.element_info.name or "").startswith(("Accept", "Download"))]
    say("offers:", [b.element_info.name for b in offers])
    if not offers:
        return
    status = lambda: [n for n in names() if any(k in n for k in ("Starting", "Receiving", "Received", " of ", "Try again", "Waiting"))]
    accept(offers[0])
    shot("just-clicked")
    say("0.3 s after the click:", status())
    time.sleep(8)
    say("8 s after:", status())
    shot("first-done")
    peer.process.kill()
    time.sleep(1)
    accept([b for b in parts(control_type="Button") if b.is_visible() and (b.element_info.name or "").startswith(("Accept", "Download"))][-1])
    time.sleep(1.5)
    say("the other side is gone:", status())
    shot("starting")
    began_here = time.monotonic()
    time.sleep(45)
    say("45 s later:", status(), told())
    shot("not-started")
    again = Peer(helper, work, "Dora")
    began_here = time.monotonic()
    while time.monotonic() - began_here < 120 and len([n for n in names() if "Saved to" in n]) < 2:
        time.sleep(1)
    say("the friend is back;", round(time.monotonic() - began_here), "s later:", [n for n in names() if "Saved to" in n], status())
    shot("friend-back")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
