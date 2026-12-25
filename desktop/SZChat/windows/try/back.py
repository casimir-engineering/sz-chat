"""A photo that is taken back while its notification shows, together with a message that stays.

back.py <published installer> <new installer> <helper> <folder>"""

import json
import pathlib
import sys

here = pathlib.Path(__file__)
import os
# As SZ Chat itself: photos in groups, words that belong to a photo, small ones come without being asked for.
os.environ["PEER_MORE"] = "groups.files groups.members files.again files.auto chats.captions"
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


@step("a photo with words")
def _():
    screen.window().close()
    time.sleep(9)
    path = photo("Boat.jpg")
    answer = bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="Our boat this morning",
                    attachments=[{"path": str(path), "display_name": path.name}])
    toast = screen.toast("Bo Lindgren")
    say("answer:", answer, "words:", [w.element_info.name for w in toast.descendants(control_type="Text")], "kept:", kept())
    shot("photo-words")
    press(toast, "Move this notification")
    time.sleep(3)
    start()


@step("taken back while it shows")
def _():
    global cy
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
    click(text="Join group", kind="Button")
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


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
