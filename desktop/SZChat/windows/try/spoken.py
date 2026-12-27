"""What came with 83: Chinese names found as they are spoken, and a group's file from a friend who has it while its sender is away.

spoken.py <new installer> <helper> <folder>"""

import json
import pathlib
import subprocess
import sys

sys.argv.insert(1, sys.argv[1])
here = pathlib.Path(__file__)
source = here.with_name("contacts.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('print("installed"')], "contacts.py", "exec"))

MORE = ("files.auto", "chats.media", "groups.owner", "groups.files", "groups.members", "groups.mention")
NAMES = ("张三", "李雷", "曾国藩", "Bo Lindgren")
print("installed", subprocess.run([str(new), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode, flush=True)
start()
time.sleep(10)
asking = lambda d: [r for r in d.get("rows", []) + d.get("requests", []) for a in r.get("actions", []) if a.get("action") == "accept_request"]
click("addFriends")
peers, box, chat = {}, {}, {}
for i, name in enumerate(NAMES):
    peer = peers[name] = Peer(helper, work, f"p{i}", MORE)
    peer.ask("set_name", name=name)
    box[name] = peer.sub("list")
    click("friendsId")
    keyboard.send_keys("^a")
    paste(peer.friends_id())
    keyboard.send_keys("{ENTER}")
    chat[name] = asking(peer.wait(box[name], asking, 120))[0]["conversation_id"]
    peer.ask("accept_request", conversation_id=chat[name])
    time.sleep(4)
click("closeAdd")
for name, peer in peers.items():
    peer.ask("send_message", conversation_id=chat[name], client_token=secrets.token_hex(16), text="Hello")
time.sleep(45 if "file" in sys.argv else 4)  # Windows shows them one after the other, over the lower right.


def right(what, good):
    if not good:
        failed.append(what)
        say("NOT RIGHT:", what)


def rows():
    """The rows at the left from top to bottom."""
    edge = screen.window().element_info.rectangle.left
    found = {}
    for w in parts(control_type="Button"):
        box_ = w.element_info.rectangle
        if w.is_visible() and 0 <= box_.left - edge < 60 and box_.width() > 200:
            found[box_.top] = w.element_info.name or ""
    return [found[top] for top in sorted(found)]


def people():
    return [w.element_info.name or "" for w in parts(control_type="ListItem") if w.is_visible()]


def which(found, names):
    return sorted(n for n in names if any(n in f for f in found))


def look(field, listed, names, cases):
    for typed_, want in cases:
        click(field)
        keyboard.send_keys("^a{DEL}")
        if typed_:
            paste(typed_)
        time.sleep(1)
        got = which(listed(), names)
        good = got == sorted(want)
        say("good" if good else "BAD", field, repr(typed_), "->", got)
        right(f"{field}: {typed_}", good)
        if typed_ in ("zs", "'"):
            shot(f"{field}-{'zs' if typed_ == 'zs' else 'apostrophe'}")
    click(field)
    keyboard.send_keys("^a{DEL}")
    time.sleep(0.6)


CASES = (("zs", ["张三"]),) if "file" in sys.argv else (("", NAMES), ("zhangsan", ["张三"]), ("zs", ["张三"]), ("ZS", ["张三"]), ("zhangs", ["张三"]), ("zhang san", ["张三"]), ("三", ["张三"]),
         ("lilei", ["李雷"]), ("zengguofan", ["曾国藩"]), ("cgf", ["曾国藩"]), ("bo", ["Bo Lindgren"]), ("'", []), ("zq", []))


@step("the chats")
def _():
    shot("chats")
    look("search", rows, NAMES, CASES)


@step("the contacts")
def _():
    click("contacts")
    time.sleep(2)
    look("findContact", people, NAMES, CASES)
    keyboard.send_keys("{ESC}")
    time.sleep(1)


@step("a folder")
def _():
    click("manageFolders")
    time.sleep(1)
    click("folderName")
    paste("工厂")
    click("saveFolder")
    time.sleep(1.5)
    keyboard.send_keys("{ESC}")
    time.sleep(1)
    shot("folder")
    look("search", rows, ("工厂",), (("", ["工厂"]), ("gongchang", ["工厂"]), ("gc", ["工厂"]), ("'", []), ("zs", [])))


@step("the licenses")
def _():
    click("menu")
    time.sleep(2)
    shot("profile")
    click("openNotices")
    time.sleep(1.5)
    shown = lambda: find("notices").iface_value.CurrentValue
    items = lambda: [i for i in parts(control_type="ListItem") if i.is_visible() and i.element_info.rectangle.width() > 0]
    names = lambda: [i.element_info.name or "" for i in items()]
    first, some = shown(), names()
    shot("licenses")
    say("licenses, at first:", some[:12], "...", repr(first[:60]))
    right("a license is shown at once", bool(some) and first.startswith(some[0]))
    # With the mouse.
    items()[3].click_input()
    time.sleep(0.6)
    say("the fourth name:", some[3], "->", repr(shown()[:50]))
    right("the mouse chooses", shown().startswith(some[3]))
    keyboard.send_keys("{DOWN}")
    time.sleep(0.6)
    say("arrow down:", some[4], "->", repr(shown()[:50]))
    right("the arrow keys choose", shown().startswith(some[4]))
    field = [f for f in parts(control_type="Edit") if f.is_visible() and (f.element_info.automation_id or "").endswith("noticesDialog.listSearch")]
    say("search fields:", [f.element_info.automation_id for f in field] or [(f.element_info.automation_id, f.element_info.name) for f in parts(control_type="Edit") if f.is_visible()])
    for typed_, want in (("pinyin", "How Chinese characters are read, pinyin-data"), ("telegram", "Telegram Desktop"), ("libsodium", "libsodium"), ("zstd", "zstd")):
        field[0].click_input()
        keyboard.send_keys("^a{DEL}")
        paste(typed_)
        time.sleep(0.8)
        say("search", typed_, "->", names(), repr(shown()[:50]))
        right("licenses: " + typed_, any(n.startswith(want) for n in names()) and shown().startswith(tuple(names())))
        if typed_ == "pinyin":
            shot("licenses-pinyin")
    field[0].click_input()
    keyboard.send_keys("^a{DEL}")
    paste("qqqq")
    time.sleep(0.8)
    say("search qqqq ->", names(), repr(shown()[:30]))
    shot("licenses-nothing")
    right("nothing found, nothing shown", not names() and not shown())
    keyboard.send_keys("^a{DEL}")
    time.sleep(0.6)
    click("closeNotices")
    time.sleep(0.6)


def pump(seconds, done, *who):
    until = time.monotonic() + seconds
    while time.monotonic() < until and not done():
        for p in who:
            try:
                p.next(time.monotonic() + 0.1)
            except TimeoutError:
                pass
    return done()


@step("a group's file while its sender is away")
def _():
    one, bo = peers["张三"], peers["Bo Lindgren"]
    one.ask("add_by_id", friends_id=bo.friends_id())
    pump(90, lambda: asking(bo.views.get(box["Bo Lindgren"], {})), one, bo)
    to_one = asking(bo.views[box["Bo Lindgren"]])[0]["conversation_id"]
    bo.ask("accept_request", conversation_id=to_one)
    find_bo = lambda: [r["conversation_id"] for r in one.views[box["张三"]].get("rows", []) if "Bo Lindgren" in json.dumps(r)]
    pump(60, find_bo, one, bo)
    pump(6, lambda: False, one, bo)
    group = one.ask("create_group", distribution="owner", title="Harbour trip", conversation_ids=[chat["张三"], find_bo()[0]], client_token=secrets.token_hex(16))["group_id"]
    theirs = bo.sub("groups")
    pump(60, lambda: any(g.get("group_id") == group for g in bo.views.get(theirs, {}).get("groups", [])), one, bo)
    bo.ask("accept_group", group_id=group)
    screen.chat("Harbour trip")
    time.sleep(1.5)
    shot("invited")
    join = [b for b in parts(control_type="Button") if b.is_visible() and (b.element_info.name or "") in ("Join", "Join group", "Accept")]
    if join:
        join[-1].click_input()
    mine, room = one.sub("group_conversation", group_id=group), bo.sub("group_conversation", group_id=group)
    say("all in it:", pump(60, lambda: sum(bool(m.get("joined")) for m in one.views.get(mine, {}).get("members", [])) >= 3, one, bo),
        [(m.get("name"), m.get("joined")) for m in one.views.get(mine, {}).get("members", [])])
    file = work / "Harbour plan.pdf"
    file.write_bytes(b"%PDF-1.4\n" + secrets.token_bytes(20_000_000))
    one.ask("send_files", conversation_id="group:" + group, files=[{"path": str(file)}], client_token=secrets.token_hex(16))
    message = lambda: next((m for m in bo.views.get(room, {}).get("messages", []) if (m.get("file") or {}).get("name") == file.name), None)
    pump(60, message, one, bo)
    bo.ask("accept_offer", transfer_id=message()["transfer_id"])
    path = lambda: ((message() or {}).get("file") or {}).get("path")
    whole = lambda: bool(path() and pathlib.Path(path()).exists() and pathlib.Path(path()).read_bytes() == file.read_bytes())
    say("Bo has it whole:", pump(90, whole, one, bo))
    find("accept_offer", seconds=40)
    shot("offered")
    one.stop()
    say("its sender is away")
    time.sleep(3)
    # A group's file stays in the app's own folder until it is saved somewhere.
    same = lambda f: f.is_file() and f.stat().st_size == file.stat().st_size and f.read_bytes() == file.read_bytes()
    mine_ = lambda: [f for place in ("LOCALAPPDATA", "APPDATA") for f in pathlib.Path(os.environ[place]).glob("SZChat/**/*") if f.name.startswith("Harbour") and same(f)]
    there_ = lambda: bool(mine_())
    before = there_()
    say("here before the click:", before)
    click("accept_offer")
    began_ = time.monotonic()
    ok = pump(90, there_, bo)
    say("here from Bo:", ok, "after", round(time.monotonic() - began_, 1), "s")
    time.sleep(1)
    say("byte for byte:", [f.name for f in mine_()])
    shot("arrived")
    right("the file comes from a friend", ok and not before)


@step("the licenses in the dark")
def _():
    subprocess.run([str(home / "SZ Chat.exe"), "--quit"], timeout=30)
    subprocess.run(["reg", "add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "/v", "AppsUseLightTheme", "/t", "REG_DWORD", "/d", "0", "/f"])
    time.sleep(5)
    subprocess.Popen([str(home / "SZ Chat.exe")], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    screen.window(60)
    time.sleep(4)
    click("menu")
    time.sleep(1.5)
    click("openNotices")
    time.sleep(1.5)
    shot("licenses-dark")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(1 if failed else 0)
