"""What came with 54: the members after an @, in a linked group and in one's own, and things of a linked chat on their way.

coming.py <new installer> <helper> <folder>"""

import pathlib

source = pathlib.Path(__file__).with_name("needs.py").read_text(encoding="utf-8")
exec(compile(source[:source.index("taps, asked = []")], "needs.py", "exec"))
import json
import secrets
import traceback

from connector import Member
from peer import Peer
from screen import typed

failed, extra, plain_send = [], {}, friends_sink.send_events
room = dict(thread="Weekend 周末", group=True, can_reply=True)


def send(ipc, to, batch):
    """What the connector of plugins/ can't say yet, as the protocol has it."""
    for record in batch:
        record.update(extra.get(record.get("text"), {}))
    plain_send(ipc, to, batch)


friends_sink.send_events = send


def say(*words):
    print(f"RESULT [{time.monotonic() - began:5.1f}]", *words, flush=True)


def paste(text):
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value $env:CLIP"], env=dict(os.environ, CLIP=text), check=True)
    keyboard.send_keys("^v")
    time.sleep(0.6)


def step(what):
    def run(work):
        try:
            work()
        except Exception:
            failed.append(what)
            print("FAILED", what, flush=True)
            traceback.print_exc()
            shot("failed")
            keyboard.send_keys("{ESC}")
    return run


def names():
    return [w.element_info.name or "" for w in parts() if w.is_visible()]


def listed():
    return [w.element_info.name for w in parts(control_type="ListItem") if w.is_visible()]


def field():
    return find("composer").iface_value.CurrentValue


def empty():
    click("composer")
    keyboard.send_keys("^a{DEL}")
    time.sleep(0.4)


def after(text):
    empty()
    paste(text)
    time.sleep(0.6)
    return listed()


def rules(name, part, chinese, accent):
    """The same for each kind of group."""
    say("@:", after("@"))
    shot("at")
    say("after a space:", after("Hello @"), "after Chinese:", after("你好@"), "wide:", after("你好＠"))
    say("mail address:", after("someone@"), "second word:", after("@" + part), "small, no accents:", after("@" + accent), "Chinese:", after("@" + chinese))
    say("nobody has it:", after("@zzz"))
    after("Hello  and goodbye")
    keyboard.send_keys("{HOME}" + "{RIGHT}" * 6)
    typed("@" + part)
    time.sleep(0.6)
    shot("in-the-middle")
    keyboard.send_keys("{ENTER}")
    time.sleep(0.4)
    typed("X")
    say("Enter in the middle, then X:", repr(field()))
    after("你好＠" + part)
    screen.press(text=name, kind="ListItem")
    say("a click after the wide one:", repr(field()))


@step("linked group")
def _():
    app.thread("room", title="Weekend 周末", group=True, can_reply=True, features=("photo", "quote", "react", "mention"))
    app.members("room", [Member("me", "Ada", me=True), Member("mei", "Mei Lin"), Member("elo", "Élodie Roux"), Member("wei", "张伟")])
    app.publish("room", "2", sender="Mei Lin", sender_id="mei", text="All here", message_timestamp_ms=int(time.time() * 1000), **room)
    time.sleep(4)
    screen.chat("Weekend")
    time.sleep(2)
    rules("Élodie Roux", "rou", "伟", "elodie")
    empty()


@step("two of the same name")
def _():
    app.members("room", [Member("me", "Ada", me=True), Member("mei", "Mei Lin"), Member("two", "Mei Lin"), Member("lina", "Mei Lina"), Member("elo", "Élodie Roux")])
    time.sleep(20)
    screen.chat("SZ Chat Feedback") if [n for n in names() if n.startswith("SZ Chat Feedback")] else keyboard.send_keys("{ESC}{ESC}")
    time.sleep(1)
    screen.chat("Weekend")
    time.sleep(1.5)
    say("listed:", after("@mei"))
    shot("same-name")
    keyboard.send_keys("{DOWN}{ENTER}")
    typed("and ")
    paste("@mei lina")
    time.sleep(0.6)
    keyboard.send_keys("{ENTER}")
    typed("please")
    say("written:", repr(field()))
    keyboard.send_keys("{ENTER}")
    until = time.monotonic() + 40
    while time.monotonic() < until:
        action = app.next_action()
        if action:
            say("the linked app gets:", repr(action.text), "for", action.mentions)
            app.finish(action, "sent")
            break
        time.sleep(0.5)
    else:
        say("FAILED: nothing came")
    shot("same-name-sent")


@step("a linked group that nobody is known of")
def _():
    app.thread("bare", title="Empty room", group=True, can_reply=True, features=("mention",))
    app.publish("bare", "1", thread="Empty room", group=True, can_reply=True, sender="Example", text="Welcome", notice=True,
                message_timestamp_ms=int(time.time() * 1000))
    time.sleep(3)
    screen.chat("Empty room")
    say("nobody known:", after("@"))
    shot("nobody")
    typed("all")
    keyboard.send_keys("{ENTER}")
    time.sleep(1.5)
    say("Enter sends then:", repr(field()), [n for n in names() if "@all" in n][:3])


@step("on its way")
def _():
    picture, sticker = work / "tile.jpg", work / "ball.png"
    Image.effect_mandelbrot((600, 400), (-2, -1.2, 1, 1.2), 90).convert("RGB").save(picture)
    Image.new("RGBA", (240, 240), (240, 140, 20, 255)).save(sticker)
    whole = "The beginning of a long text. " + "And then it goes on for a while. " * 12
    extra["Photo one"] = {"coming": {"kind": "photo", "width": 600, "height": 400}}
    extra["Sticker one"] = {"coming": {"kind": "sticker", "width": 240, "height": 240, "caption": False}}
    extra["Photo two"] = {"coming": {"kind": "photo", "state": "failed", "width": 600, "height": 400, "caption": False}}
    extra["The beginning of a long text."] = {"partial": True}
    say_in = lambda key, **what: app.publish("room", key, sender="Mei Lin", sender_id="mei", message_timestamp_ms=int(time.time() * 1000), **what, **room)
    keyboard.send_keys("{ESC}")
    screen.chat("Weekend")
    say_in("c1", text="Photo one")
    say_in("c2", text="Sticker one")
    time.sleep(3)
    shot("empty-places")
    say("on their way:", [n for n in names() if n in ("Picture", "Sticker", "Photo one", "Sticker one")])
    say_in("c1", text="Photo one now here", media=Media.of(picture), update=True)
    say_in("c2", media=Media.of(sticker, sticker=True), update=True)
    time.sleep(4)
    shot("here")
    say_in("c3", text="Photo two")
    say_in("c4", text="The beginning of a long text.")
    time.sleep(3)
    shot("failed-and-half")
    say("not come, and half:", [n for n in names() if "load" in n.lower() or "rest" in n.lower() or "beginning" in n][:8])
    say_in("c4", text=whole, update=True)
    time.sleep(3)
    say("the whole text:", any("goes on" in n for n in names()), "rest line left:", any("rest" in n.lower() for n in names()))
    shot("whole")


@step("own groups")
def _():
    screen.press(text="Chats", kind="TabItem")
    people = []
    for name in ("Bo Lindgren", "Élodie Roux", "张伟"):
        peer = Peer(helper, work, f"q{len(people)}")
        peer.ask("set_name", name=name)
        box = peer.sub("list")
        asking = lambda d: [r for r in d.get("rows", []) + d.get("requests", []) for a in r.get("actions", []) if a.get("action") == "accept_request"]
        click("addFriends")
        click("friendsId")
        keyboard.send_keys("^a")
        paste(peer.friends_id())
        keyboard.send_keys("{ENTER}")
        key = asking(peer.wait(box, asking, 120))[-1]["conversation_id"]
        peer.ask("accept_request", conversation_id=key)
        time.sleep(4)
        click("closeAdd")
        people.append((peer, box, key))
    click("newGroup")
    click("groupName")
    typed("Harbour")
    for name in ("Bo Lindgren", "Élodie Roux", "张伟"):
        click(text=name, kind="ListItem")
        keyboard.send_keys("{SPACE}")
    time.sleep(0.5)
    shot("ticked")
    click("create_group")
    time.sleep(3)
    for peer, box, _ in people:
        groups = peer.sub("groups")
        data = peer.wait(groups, lambda d: "Harbour" in str(d), 60)
        peer.ask("accept_group", group_id=[g["group_id"] for g in peer.views[groups]["groups"] if "Harbour" in str(g)][0])
    time.sleep(4)
    screen.chat("Harbour")
    time.sleep(2)
    rules("Élodie Roux", "rou", "伟", "elodie")
    keyboard.send_keys("{ENTER}")
    time.sleep(2)
    shot("own-sent")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
