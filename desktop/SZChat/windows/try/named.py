"""What came with 58: naming people in one's own groups, and being named there, in a muted group too.

named.py <published installer> <new installer> <helper> <folder>"""

import pathlib

source = pathlib.Path(__file__).with_name("crowd.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("photo and file to a group")')].replace('"groups.members"]', '"groups.members", "groups.mention"]'), "crowd.py", "exec"))


def lines():
    edge = screen.window().element_info.rectangle.left
    found = {}
    for w in parts():
        box = w.element_info.rectangle
        if w.element_info.control_type in ("Button", "CheckBox") and w.is_visible() and 0 <= box.left - edge < 60 and box.width() > 200:
            found[box.top] = (w.element_info.name or "", box)
    return [found[top] for top in sorted(found)]


def row(name):
    return [text for text, box in lines() if name in text]


def on_row(name, button="right"):
    box = [box for text, box in lines() if name in text][0]
    screen.mouse.click(button, (box.left + 90, (box.top + box.bottom) // 2))
    time.sleep(0.8)


def listed():
    return [w.element_info.name for w in parts(control_type="ListItem") if w.is_visible()]


def words(peer, view, text):
    """That message as somebody else has it."""
    found = lambda d: [m for m in d.get("messages", []) if text in json.dumps(m, ensure_ascii=False)]
    m = found(peer.wait(view, found, 60))[-1]
    return {"text": m.get("text"), "mentioned": m.get("mentioned", False)}


def me(peer, view):
    """What I am called there, and the ID that goes with it."""
    people = peer.wait(view, lambda d: d.get("members"), 30)["members"]
    mine = [m for m in people if not m.get("self") and not any(n in m["name"] for n in chat_of)]
    return mine[0]["conversation_id"], mine[0].get("alias") or mine[0]["name"]


def write(peer, key, text, *who):
    peer.ask("send_message", conversation_id="group:" + key, text=text, client_token=secrets.token_hex(16),
             mentions=[{"conversation_id": a, "name": b} for a, b in who])


@step("name somebody")
def _():
    global gid, bo_sees, dora_sees
    group("Harbour", "Bo Lindgren", "Dora Quist")
    gid, bo_sees = join(bo, "Harbour")
    _, dora_sees = join(dora, "Harbour")
    time.sleep(5)
    screen.chat("Harbour")
    time.sleep(1.5)
    click("composer")
    typed("Hello @")
    time.sleep(1)
    say("listed:", listed())
    shot("listed")
    typed("dor")
    time.sleep(0.6)
    keyboard.send_keys("{ENTER}")
    typed("look")
    say("written:", repr(find("composer").iface_value.CurrentValue))
    keyboard.send_keys("{ENTER}")
    say("Dora has:", words(dora, dora_sees, "look"), "Bo has:", words(bo, bo_sees, "look"))
    shot("sent")


@step("be named")
def _():
    screen.chat("Dora Quist")
    who = me(bo, bo_sees)
    write(bo, gid, "Nobody in particular")
    time.sleep(3)
    say("an ordinary message:", row("Harbour"))
    write(bo, gid, f"@{who[1]} please look", who)
    time.sleep(3)
    say("named:", row("Harbour"))
    shot("named")
    screen.chat("Harbour")
    time.sleep(2)
    say("read:", row("Harbour"))
    shot("read")


@step("be named in a muted group")
def _():
    screen.chat("Dora Quist")
    on_row("Harbour")
    click(text="Mute", kind="MenuItem")
    time.sleep(3)
    say("muted; notifications before:", screen.notices())
    who = me(bo, bo_sees)
    write(bo, gid, "Quiet one")
    time.sleep(6)
    say("an ordinary message:", row("Harbour"), "notifications:", screen.notices())
    write(bo, gid, f"@{who[1]} wake up", who)
    time.sleep(6)
    say("named:", row("Harbour"), "notifications:", screen.notices())
    shot("muted-named")


@step("as a guest")
def _():
    bo.ask("add_by_id", friends_id=eve.friends_id())
    box = eve.sub("list")
    eve.ask("accept_request", conversation_id=asking(eve.wait(box, asking, 90))[-1]["conversation_id"])
    time.sleep(6)
    list_ = bo.sub("list")
    third = lambda d: [r["conversation_id"] for r in d.get("rows", []) if "Eve Park" in json.dumps(r) and not r.get("actions")]
    both = [chat, third(bo.wait(list_, third, 60))[0]]
    bo.ask("create_group", distribution="owner", title="Trip", conversation_ids=both, client_token=secrets.token_hex(16))
    screen.chat("Trip")
    time.sleep(1)
    click(text="Join group", kind="Button")
    _, eve_sees = join(eve, "Trip")
    time.sleep(8)
    click("composer")
    typed("@")
    time.sleep(1)
    say("listed for a guest:", listed())
    shot("guest")
    typed("eve")
    time.sleep(0.6)
    keyboard.send_keys("{ENTER}")
    typed("are you in")
    keyboard.send_keys("{ENTER}")
    say("Eve has:", words(eve, eve_sees, "are you in"))


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
