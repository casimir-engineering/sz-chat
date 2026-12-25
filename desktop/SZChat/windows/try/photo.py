"""A photo in a notification: small, large, without and with words, taken back, dismissed. And the files it leaves.

photo.py <published installer> <new installer> <helper> <folder>"""

import pathlib
import sys

here = pathlib.Path(__file__)
source = here.with_name("agent.py").read_text(encoding="utf-8")
source = source[:source.index('def speak(asked)')]
exec(compile(source, str(here.with_name("agent.py")), "exec"))
import tempfile
from PIL import Image, ImageDraw
from toast import press

view = bo.ask("open_conversation", conversation_id=chat)["subscription"]


def left():
    return sorted((p.name[-12:], p.stat().st_size) for p in pathlib.Path(tempfile.gettempdir()).glob("*/*.png") if "SZ" in p.parent.name)


def picture(name, size, noise=False):
    image = Image.effect_noise(size, 90).convert("RGB") if noise else Image.new("RGB", size, (40, 120, 160))
    draw = ImageDraw.Draw(image)
    draw.rectangle((0, 0, size[0] - 1, size[1] - 1), outline=(230, 40, 40), width=max(size) // 30)
    draw.ellipse((size[0] // 4, size[1] // 4, size[0] // 2, size[1] // 2), fill=(250, 220, 60))
    path = pathlib.Path(work) / name
    image.save(path)
    return path


def send(path, **more):
    began_at = time.monotonic()
    bo.ask("send_files", conversation_id=chat, client_token=secrets.token_hex(16), files=[{"path": str(path), "display_name": path.name}], **more)
    toast = screen.toast("Bo Lindgren")
    say(path.name, "notification after", round(time.monotonic() - began_at - 1.5, 1), "s:", [w.element_info.name for w in toast.descendants(control_type="Text")],
        "pictures:", [str(w.element_info.rectangle) for w in toast.descendants(control_type="Image")])
    shot("photo-" + path.stem)
    say("files:", left())
    return toast


screen.window().close()
time.sleep(9)
toast = send(picture("wide.jpg", (1600, 1000)))
press(toast, "Move this notification")
time.sleep(4)
toast = send(picture("tall.png", (900, 2400)))
press(toast, "Move this notification")
time.sleep(4)
toast = send(picture("large.jpg", (5000, 4000), noise=True))
press(toast, "Mark as read")
time.sleep(4)
say("after Mark as read:", left())


path = picture("words.jpg", (1200, 800))
bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="Our boat this morning",
       attachments=[{"path": str(path), "display_name": path.name}])
toast = screen.toast("Bo Lindgren")
say("words:", [w.element_info.name for w in toast.descendants(control_type="Text")])
shot("photo-words")
say("Bo's side:", [(i.get("text"), i.get("media"), i.get("direction")) for i in bo.views[view]["items"]][-3:])
press(toast, "Move this notification")
time.sleep(3)
keyboard.send_keys("{VK_LWIN down}a{VK_LWIN up}")  # what Windows keeps, and whether the pictures are still in it
time.sleep(3)
shot("kept")
keyboard.send_keys("{ESC}")
time.sleep(2)
path = picture("secret.jpg", (1200, 800))
before = {i.get("item_id") for i in bo.views[view]["items"]}
toast = send(path)
item = [i for i in bo.views[view]["items"] if i.get("item_id") not in before and i.get("direction") == "out"][-1]
say("its actions:", [a.get("action") for a in item.get("actions", [])])
bo.ask("recall_message", conversation_id=chat, item_id=item["item_id"])
time.sleep(5)
shot("taken-back")
say("after it was taken back:", left(), "kept by Windows:", screen.notices())
say("done")
os._exit(0)
