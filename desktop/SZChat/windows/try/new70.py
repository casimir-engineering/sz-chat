"""What came with 70: copying part of a message, a background for the chats, and a photo taken back while its notification shows.

new70.py <published installer> <new installer> <helper> <folder>"""

import json
import pathlib
import sys

here = pathlib.Path(__file__)
source = here.with_name("agent.py").read_text(encoding="utf-8")
source = source[:source.index('def speak(asked)')]
exec(compile(source, str(here.with_name("agent.py")), "exec"))
from PIL import Image, ImageDraw
from pywinauto import mouse
from toast import front, press

view = bo.ask("open_conversation", conversation_id=chat)["subscription"]
local = pathlib.Path(os.environ["LOCALAPPDATA"])


def clip(text=None):
    if text is not None:
        return subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value $env:CLIP"], env=dict(os.environ, CLIP=text), check=True)
    return subprocess.run(["powershell", "-NoProfile", "-Command", "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-Clipboard -Raw"],
                          capture_output=True, text=True, encoding="utf-8").stdout.strip()


def photo(name, size=(1600, 1000)):
    image = Image.new("RGB", size, (40, 120, 160))
    draw = ImageDraw.Draw(image)
    draw.rectangle((0, 0, size[0] - 1, size[1] - 1), outline=(230, 40, 40), width=size[0] // 20)
    path = pathlib.Path(work) / name
    image.save(path)
    return path


def kept():
    """What Windows keeps for SZ Chat, with the pictures in it."""
    script = """[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.UI.Notifications.ToastNotificationManager]::History.GetHistory('Shenzhen.SZChat') | ForEach-Object { $_.Content.InnerText + ' | photo: ' + $_.Content.GetXml().Contains('-photo.png') }"""
    return subprocess.run(["powershell", "-NoProfile", "-Command", script], capture_output=True, text=True).stdout.split("\n")[:-1]


@step("part of a message")
def _():
    write("Meet at the harbour at eight, https://example.com/map shows the way")
    box = bubble("Meet at the harbour").element_info.rectangle
    say("the words:", str(box))
    y = (box.top + box.bottom) // 2 if box.height() < 30 else box.top + 10
    clip("before")
    mouse.press("left", (box.left + 2, y))
    for x in range(box.left + 10, box.left + 82, 8):
        mouse.move((x, y))
        time.sleep(0.03)
    mouse.release("left", (box.left + 80, y))
    time.sleep(0.5)
    shot("dragged")
    keyboard.send_keys("^c")
    time.sleep(0.5)
    say("Ctrl+C:", repr(clip()))
    mouse.click("right", (box.left + 30, y))
    time.sleep(0.8)
    shot("menu")
    clip("before")
    click("copySelectedAction") if there("copySelectedAction") else click(text="Copy selected text")
    time.sleep(0.5)
    say("in the menu:", repr(clip()))
    mouse.click("left", (box.right + 60, box.top - 200))
    time.sleep(0.5)
    shot("beside")
    mouse.double_click("left", (box.left + 80, y))
    time.sleep(0.5)
    keyboard.send_keys("^c")
    time.sleep(0.5)
    say("a double click:", repr(clip()))
    click("composer")
    keyboard.send_keys("^v")
    time.sleep(0.5)
    say("pasted:", repr(value("composer")))
    keyboard.send_keys("^a{DEL}")


def background():
    click("menu") if there("menuProfile") else screen.press("menu")
    time.sleep(0.6)
    screen.press("menuSettings")
    time.sleep(1)
    screen.press("chatBackground")
    time.sleep(1)


def look(name):
    keyboard.send_keys("{ESC}")
    time.sleep(1)
    shot(name)
    say(name, "file:", [str(p.relative_to(local)) for p in local.rglob("Chat background.jpg")])


@step("a color behind the chats")
def _():
    background()
    shot("choices")
    screen.press("background-Purple")
    screen.press("saveBackground")
    time.sleep(1)
    look("purple")


@step("a photo behind the chats")
def _():
    path = photo("Behind.jpg", (3000, 2000))
    background()
    screen.press("backgroundPhoto")
    time.sleep(2)
    clip(str(path))
    keyboard.send_keys("^v{ENTER}")
    time.sleep(2)
    shot("photo-chosen")
    screen.press("saveBackground")
    time.sleep(1)
    look("photo")


@step("after a restart, at 125 and 150 percent")
def _():
    for scale in ("1.25", "1.5"):
        leave()
        os.environ["QT_SCALE_FACTOR"] = scale
        start()
        screen.chat("Bo Lindgren")
        time.sleep(2)
        shot("photo-" + scale)
    background()
    screen.press("background-Green")
    screen.press("saveBackground")
    time.sleep(1)
    look("green-1.5")
    leave()
    os.environ["QT_SCALE_FACTOR"] = "1.25"
    start()
    screen.chat("Bo Lindgren")
    time.sleep(2)
    shot("green-1.25")
    leave()
    del os.environ["QT_SCALE_FACTOR"]
    start()


@step("a photo with words")
def _():
    screen.window().close()
    time.sleep(9)
    path = photo("Boat.jpg")
    bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="Our boat this morning",
           attachments=[{"path": str(path), "display_name": path.name}])
    toast = screen.toast("Bo Lindgren")
    say("words:", [w.element_info.name for w in toast.descendants(control_type="Text")])
    shot("photo-words")
    time.sleep(1)
    view = bo.ask("open_conversation", conversation_id=chat)["subscription"]
    bo.wait(view, lambda d: d.get("items"))
    say("Bo sent:", json.dumps(bo.views[view]["items"][-2:], ensure_ascii=False)[:1500])
    say("kept:", kept())
    press(toast, "Move this notification")
    time.sleep(4)
    say("kept later:", kept())


@step("taken back while it shows")
def _():
    global cy
    start()
    cy = Peer(helper, work, "cy")
    cy.ask("set_name", name="Cy")
    cybox, bobox = cy.sub("list"), bo.sub("list")
    bo.ask("add_by_id", friends_id=cy.friends_id())
    cy.ask("accept_request", conversation_id=asking(cy.wait(cybox, asking, 120))[-1]["conversation_id"])
    third = lambda d: [r["conversation_id"] for r in d.get("rows", []) if '"Cy"' in json.dumps(r) and not r.get("actions")]
    time.sleep(6)
    group = bo.ask("create_group", distribution="owner", title="Weekend", conversation_ids=[chat, third(bo.wait(bobox, third, 60))[0]],
                   client_token=secrets.token_hex(16))["group_id"]
    seen = bo.sub("group_conversation", group_id=group)
    screen.chat("Weekend")
    time.sleep(2)
    shot("invited")
    [w for w in screen.window().descendants(control_type="Button") if w.element_info.name == "Join group"][0].click_input()
    time.sleep(2)
    shot("joined")
    bo.wait(seen, lambda d: d.get("can_send") and d.get("joined_count", 0) >= 2, 60)
    time.sleep(2)
    screen.window().close()
    time.sleep(9)
    for turn, wait in enumerate((0, 6), 1):
        path = photo(f"Secret{turn}.jpg")
        bo.ask("send_group_message", group_id=group, text=f"Look at this {turn}", client_token=secrets.token_hex(16))
        bo.ask("send_files", conversation_id="group:" + group, client_token=secrets.token_hex(16), files=[{"path": str(path), "display_name": path.name}])
        toast = screen.toast("Look at this" if turn == 1 else f"this {turn}")
        shot(f"both-{turn}")
        say(turn, "both:", [w.element_info.name for w in toast.descendants(control_type="Text")], "kept while it shows:", kept())
        time.sleep(wait)
        item = [m for m in bo.views[seen]["messages"] if m.get("media") == "photo" or "photo" in json.dumps(m)][-1]
        bo.ask("recall_message", conversation_id="group:" + group, item_id=item["history_id"])
        for _ in range(3):
            time.sleep(3)
            say(turn, "after taking it back:", kept())
        shot(f"back-{turn}")
        time.sleep(4)


@step("a link still opens")
def _():
    box = bubble("Meet at the harbour").element_info.rectangle
    for x in range(box.left + 190, box.right, 25):
        mouse.click("left", (x, box.top + 10))
        time.sleep(1.5)
        if "SZ Chat" not in front():
            break
    time.sleep(4)
    say("in front after the click:", front(), "at", x - box.left)
    shot("link")
    if "SZ Chat" not in front():
        keyboard.send_keys("%{F4}")
        time.sleep(1)


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
