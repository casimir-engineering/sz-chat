"""What came with 55: photos and files in one's own groups, and who is in them.

crowd.py <published installer> <new installer> <helper> <folder>"""

import pathlib

source = pathlib.Path(__file__).with_name("translate.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("menu")')].replace('bo = Peer(helper, work, "bo")', 'bo = Peer(helper, work, "bo", ABLE)')
             .replace("SENTENCE =", 'ABLE = ["groups.files", "groups.members"]\nSENTENCE =', 1), "translate.py", "exec"))
import json

from PIL import Image

chat_of = {"Bo Lindgren": (bo, chat)}
for name, able in (("Dora Quist", ABLE), ("Eve Park", ABLE), ("Old Finn", ())):
    peer = Peer(helper, work, name.split()[0], able)
    peer.ask("set_name", name=name)
    box = peer.sub("list")
    click("addFriends")
    click("friendsId")
    keyboard.send_keys("^a")
    paste(peer.friends_id())
    keyboard.send_keys("{ENTER}")
    key = asking(peer.wait(box, asking, 120))[-1]["conversation_id"]
    peer.ask("accept_request", conversation_id=key)
    time.sleep(4)
    click("closeAdd")
    chat_of[name] = (peer, key)
dora, eve, finn = (chat_of[n][0] for n in ("Dora Quist", "Eve Park", "Old Finn"))


def join(peer, title):
    """Accepts the invitation; the group's ID and the view of it."""
    groups = peer.sub("groups")
    row = lambda d: [g for g in d.get("groups", []) if title in json.dumps(g, ensure_ascii=False)]
    key = row(peer.wait(groups, row, 60))[-1]["group_id"]
    peer.ask("accept_group", group_id=key)
    return key, peer.sub("group_conversation", group_id=key)


def group(title, *people):
    click("newGroup")
    click("groupName")
    typed(title)
    for name in people:
        click(text=name, kind="ListItem")
        keyboard.send_keys("{SPACE}")
    click("create_group")
    time.sleep(3)


def clip(file):
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -LiteralPath $env:CLIP"], env=dict(os.environ, CLIP=str(file)), check=True)


def media(view):
    return [m for m in view.get("messages", []) + view.get("items", []) if m.get("file") or m.get("media")]


def brief(items):
    return [{k: v for k, v in i.items() if k in ("text", "media", "state", "status_label", "file", "caption", "sender")} for i in items]


def last_words():
    return [n for n in names() if any(k in n.lower() for k in ("update", "can’t", "can't", "left", "removed", "invit", "joined", "add"))][:14]


picture = work / "harbour.jpg"
Image.effect_mandelbrot((900, 600), (-2, -1.2, 1, 1.2), 90).convert("RGB").save(picture)
paper = work / "清单 list.pdf"
paper.write_bytes(b"%PDF-1.4\n" + secrets.token_bytes(3_000_000))


@step("photo and file to a group")
def _():
    global gid, seen, dora_seen
    group("Harbour", "Bo Lindgren", "Dora Quist")
    gid, seen = join(bo, "Harbour")
    _, dora_seen = join(dora, "Harbour")
    time.sleep(6)
    screen.chat("Harbour")
    time.sleep(1.5)
    say("paper clip:", bool(there("attach")), "microphone:", bool(there("recordVoice")), last_words())
    clip(picture)
    click("composer")
    keyboard.send_keys("^v")
    time.sleep(1.5)
    typed("From the pier")
    shot("photo-ready")
    began = time.monotonic()
    keyboard.send_keys("{ENTER}")
    whole = lambda d: [m for m in media(d) if (m.get("file") or {}).get("path")]
    for peer, view in ((bo, seen), (dora, dora_seen)):
        there_now = whole(peer.wait(view, whole, 90))
        path = pathlib.Path(there_now[-1]["file"]["path"])
        say(peer.name, "has the photo after", round(time.monotonic() - began, 1), "s, the same bytes:", path.read_bytes() == picture.read_bytes(), brief(there_now[-1:]))
    clip(paper)
    click("composer")
    keyboard.send_keys("^v")
    time.sleep(1.5)
    keyboard.send_keys("{ENTER}")
    named = lambda d: [m for m in media(d) if "list.pdf" in json.dumps(m, ensure_ascii=False)]
    say("Bo sees the file:", brief(named(bo.wait(seen, named, 60))[-1:]))
    time.sleep(2)
    shot("sent")


@step("photo and file from a group")
def _():
    send = lambda text, file: bo.ask("send_message", conversation_id="group:" + gid, text=text, client_token=secrets.token_hex(16),
                                     attachments=[{"path": str(file), "display_name": file.name}])
    other = work / "boat.jpg"
    Image.effect_mandelbrot((900, 600), (-1, -0.6, 0.2, 0.6), 60).convert("RGB").save(other)
    send("Ours is the left one", other)
    find(text="Ours is the left one", seconds=60)
    time.sleep(6)
    shot("photo-came")
    price = work / "prices.pdf"
    price.write_bytes(b"%PDF-1.4\n" + secrets.token_bytes(2_000_000))
    send("", price)
    find(text="prices.pdf", seconds=60)
    time.sleep(1.5)
    shot("file-came")
    offers = [b for b in parts(control_type="Button") if b.is_visible() and any(k in (b.element_info.name or "") for k in ("Download", "Accept"))]
    say("offers:", [b.element_info.name for b in offers])
    if offers:
        offers[-1].click_input()
    kept = pathlib.Path(os.environ["LOCALAPPDATA"])
    until = time.monotonic() + 60
    found = []
    while time.monotonic() < until and not found:
        found = [f for root in (kept, pathlib.Path.home() / "Downloads") for f in root.rglob("prices*.pdf") if f.stat().st_size == price.stat().st_size]
        time.sleep(1)
    say("the file is here:", ["…" + str(f)[-60:] for f in found], "the same bytes:", bool(found) and found[0].read_bytes() == price.read_bytes())
    time.sleep(1.5)
    shot("file-here")


def details():
    if not there("memberList"):
        click("members")
        time.sleep(1.5)


def members():
    return [w.element_info.name for w in parts(control_type="ListItem") if w.is_visible()]


@step("add and remove people")
def _():
    details()
    say("members:", members(), last_words())
    shot("details")
    click("addPeople")
    time.sleep(1)
    shot("add-people")
    say("can be added:", members(), last_words())
    click(text="Eve Park", kind="ListItem")
    keyboard.send_keys("{SPACE}")
    click("sendInvitations")
    time.sleep(1)
    _, eve_seen = join(eve, "Harbour")
    time.sleep(4)
    say("members:", members())
    shot("added")
    find(text="Dora Quist", kind="ListItem").click_input(button="right")
    time.sleep(0.8)
    shot("member-menu")
    click(text="Remove from group", kind="MenuItem")
    time.sleep(1)
    shot("remove-asked")
    say("question:", [n for n in names() if "Dora" in n and len(n) > 14][:4])
    [b for b in parts(control_type="Button") if (b.element_info.name or "").startswith("Remove")][-1].click_input()
    out = dora.wait(dora_seen, lambda d: d.get("notice"), 60)
    say("Dora reads:", out["notice"], "; can write:", out.get("can_send"))
    time.sleep(2)
    say("members:", members())
    click("infoBack")
    time.sleep(1)
    say("lines in the chat:", [n for n in names() if any(k in n for k in ("joined", "removed", "added", "invited", "left"))][:8])
    shot("lines")


@step("a group with an older version in it")
def _():
    group("Workshop", "Bo Lindgren", "Old Finn")
    join(bo, "Workshop")
    join(finn, "Workshop")
    time.sleep(6)
    screen.chat("Workshop")
    time.sleep(1.5)
    say("paper clip:", bool(there("attach")), "microphone:", bool(there("recordVoice")))
    clip(picture)
    click("composer")
    keyboard.send_keys("^v")
    time.sleep(1)
    say("pasting a picture:", last_words())
    shot("older")
    details()
    say("details:", last_words())
    shot("older-details")
    click("infoBack")


@step("leave")
def _():
    rows = [k for n, (p, k) in chat_of.items() if n == "Bo Lindgren"]
    eve_id = "Eve Park"
    bo.ask("add_by_id", friends_id=eve.friends_id())
    box = eve.sub("list")
    eve.ask("accept_request", conversation_id=asking(eve.wait(box, asking, 90))[-1]["conversation_id"])
    time.sleep(6)
    list_ = bo.sub("list")
    third = lambda d: [r["conversation_id"] for r in d.get("rows", []) if eve_id in json.dumps(r) and not r.get("actions")]
    both = [chat, third(bo.wait(list_, third, 60))[0]]
    key = bo.ask("create_group", distribution="owner", title="Trip", conversation_ids=both, client_token=secrets.token_hex(16))["group_id"]
    screen.chat("Trip")
    time.sleep(1)
    click(text="Join group", kind="Button")
    join(eve, "Trip")
    time.sleep(4)
    view = bo.sub("group_conversation", group_id=key)
    details()
    shot("guest-details")
    click("leaveGroup")
    time.sleep(1)
    shot("leave-asked")
    say("question:", [n for n in names() if "leave" in n.lower() or "Trip" in n][:6])
    [b for b in parts(control_type="Button") if (b.element_info.name or "").startswith("Leave")][-1].click_input()
    time.sleep(3)
    if there("infoBack"):
        click("infoBack")
    say("I read:", [n for n in names() if "left" in n.lower()][:4], "; text field:", bool(there("composer")))
    say("Bo reads:", [m for m in bo.wait(view, lambda d: "left" in json.dumps(d), 60)["messages"] if m.get("kind") == "event"][-1:])
    shot("left")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
