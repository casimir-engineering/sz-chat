"""Received files and their names, before and after an update.

filenames.py <old installer> <new installer, or -> <the old one's helper> <folder> [the new one's helper]"""

import pathlib
import sys

fixed = None if sys.argv[2] == "-" else pathlib.Path(sys.argv[2]).resolve()
sys.argv[2] = sys.argv[1]
newer = pathlib.Path(sys.argv[5]).resolve() if len(sys.argv) > 5 else None
source = pathlib.Path(__file__).with_name("translate.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("menu")')], "translate.py", "exec"))

only = os.environ.get("ONLY")
every = step
step = lambda what: every(what) if not only or only in what else (lambda run: None)
downloads = pathlib.Path.home() / "Downloads"
sent = {}


def rows():
    edge = screen.window().element_info.rectangle.left
    found = {}
    for w in parts(control_type="Button"):
        name, box = w.element_info.name or "", w.element_info.rectangle
        if w.is_visible() and 0 <= box.left - edge < 60 and box.width() > 200:
            found[box.top] = name
    return [found[top] for top in sorted(found)]


def give(name, size=70_000):
    """Bo sends a file of that name, as a Mac or a phone can have it."""
    real = work / f"f{len(sent)}.bin"
    real.write_bytes(secrets.token_bytes(size))
    sent[name] = real.read_bytes()
    bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="", attachments=[{"path": str(real), "display_name": name}])


def take(seconds=20):
    """Accepts what waits for it."""
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        ask = [b for b in parts(control_type="Button") if b.is_visible() and b.element_info.name == "Accept"]
        if ask:
            before = len(parts(control_type="Button"))
            ask[-1].click_input()
            time.sleep(0.8)
            if len(parts(control_type="Button")) > before:
                click(text="Accept", kind="Button")
            time.sleep(3)
            return True
        time.sleep(0.5)
    return False


def files():
    """What lies in Downloads, and which of the sent ones it is."""
    return {f.name: next((n for n, b in sent.items() if b == f.read_bytes()), "?") for f in downloads.iterdir() if f.is_file() and f.suffix != ".ini"}


def seen():
    return [n for n in names() if any(k in n for k in ("Saved to", "Receiv", "Finishing", "arrive", "Waiting for", "Starting", "Couldn", "Setting", "Try again"))]


def version():
    import win32api
    info = win32api.GetFileVersionInfo(str(home / "SZ Chat.exe"), "\\")
    return info["FileVersionLS"] >> 16, info["FileVersionLS"] & 65535


@step("before the repair")
def _():
    say("version:", version(), "chats:", rows())
    write("A message from before")
    time.sleep(2)
    give("plan.pdf")
    say("accepted:", take())
    say("an ordinary name:", files(), seen())
    give("Who comes?.pdf")
    say("accepted:", take())
    time.sleep(5)
    say("Who comes?.pdf:", files(), seen())
    shot("arrived")
    leave()
    start()
    time.sleep(12)
    say("after a restart, chats:", rows(), seen())
    shot("restarted")


@step("the update button there")
def _():
    click("menu")
    seen_, start_ = [], time.monotonic()
    while time.monotonic() - start_ < 150:
        now = find("appUpdate").element_info.name
        if now not in seen_:
            seen_.append(now)
            if now.startswith(("Check", "Retry")) and now != "Checking…":
                click("appUpdate")
        if "Restart" in now or now.startswith("Up to date"):
            break
        time.sleep(0.2)
    say("the button said:", seen_)
    shot("update-button")
    if "Restart" in seen_[-1]:
        before = version()
        click("appUpdate")
        time.sleep(1)
        [w for w in parts(control_type="Button") if w.element_info.name == "Restart"][-1].click_input()
        time.sleep(4)
        start_ = time.monotonic()
        while time.monotonic() - start_ < 90 and not (version() != before and screen.windows()):
            time.sleep(0.5)
        say("updated by itself from", before, "to", version(), "window back:", bool(screen.windows()))
        time.sleep(8)
        say("chats:", rows())
        if any("Bo Lindgren" in r for r in rows()):
            screen.chat("Bo Lindgren")
            time.sleep(3)
            say("the message is there:", any("A message from before" in n for n in names()), "files:", files(), seen())
        shot("updated")
    else:
        keyboard.send_keys("{ESC}")


@step("the update over it")
def _():
    if not fixed:
        return
    print("installed", subprocess.run([str(fixed), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode, flush=True)
    time.sleep(3)
    start()
    time.sleep(10)
    say("version:", version(), "chats:", rows())
    screen.chat("Bo Lindgren")
    time.sleep(3)
    say("called in the chat:", [n for n in names() if "Who comes" in n][:2])
    say("the message is there:", any("A message from before" in n for n in names()), "files:", files(), seen())
    shot("repaired")


@step("new files with such names")
def _():
    if not fixed:
        return
    for name in ("Who comes?.pdf", "a:b.txt", "CON.txt", "nul", 'a "b" <c> |d*.txt', "ends with dots...", "COM1.tar.gz"):
        give(name)
        took = take()
        time.sleep(2)
        say(repr(name), "accepted:", took, "is now:", [n for n, of in files().items() if of == name], seen()[-1:])
    shot("new-names")
    leave()
    start()
    time.sleep(6)
    say("after a restart, chats:", rows())
    screen.chat("Bo Lindgren")
    write("And on we go")
    time.sleep(3)
    say("new messages come in:", any("And on we go" in n for n in names()))
    shot("after")


@step("a file that can't be kept for another reason")
def _():
    if not fixed:
        return
    everyone = "*S-1-1-0"
    kept = [p for p in pathlib.Path(os.environ["LOCALAPPDATA"]).glob("SZChat/**/received") if p.is_dir()]
    say("closed for new files:", [str(p)[-40:] for p in kept], [subprocess.run(["icacls", str(p), "/deny", everyone + ":(WD)"], capture_output=True).returncode for p in (downloads, *kept)])
    give("later.pdf")
    say("accepted:", take())
    time.sleep(4)
    say("nowhere to put it:", "later.pdf" in files().values(), seen()[-1:])
    leave()
    start()
    time.sleep(6)
    say("after a restart, chats:", rows())
    shot("not-kept")
    leave()
    say("open again:", [subprocess.run(["icacls", str(p), "/remove:d", everyone], capture_output=True).returncode for p in (downloads, *kept)])
    start()
    time.sleep(6)
    say("after one more, chats:", rows(), "the file:", [n for n, of in files().items() if of == "later.pdf"])


@step("in a group")
def _():
    if not newer:
        return
    people = {}
    for name in ("Ann Berg", "Cy Morgan"):
        peer = people[name] = Peer(newer, work, name.split()[0], ["groups.files", "groups.members"])
        peer.ask("set_name", name=name)
        box = peer.sub("list")
        click("addFriends")
        click("friendsId")
        keyboard.send_keys("^a")
        paste(peer.friends_id())
        keyboard.send_keys("{ENTER}")
        peer.ask("accept_request", conversation_id=asking(peer.wait(box, asking, 120))[-1]["conversation_id"])
        time.sleep(4)
        click("closeAdd")
    ann = people["Ann Berg"]
    click("newGroup")
    click("groupName")
    typed("Harbour")
    for name in people:
        click(text=name, kind="ListItem")
        keyboard.send_keys("{SPACE}")
    click("create_group")
    time.sleep(3)
    other = people["Cy Morgan"].sub("groups")
    there_ = lambda d: [g for g in d.get("groups", []) if "Harbour" in str(g)]
    people["Cy Morgan"].ask("accept_group", group_id=there_(people["Cy Morgan"].wait(other, there_, 60))[-1]["group_id"])
    groups = ann.sub("groups")
    row = lambda d: [g for g in d.get("groups", []) if "Harbour" in str(g)]
    key = row(ann.wait(groups, row, 60))[-1]["group_id"]
    ann.ask("accept_group", group_id=key)
    time.sleep(6)
    screen.chat("Harbour")
    real = work / "plan-of-ann.bin"
    real.write_bytes(secrets.token_bytes(90_000))
    ann.ask("send_message", conversation_id="group:" + key, client_token=secrets.token_hex(16), text="", attachments=[{"path": str(real), "display_name": "Who comes?.pdf"}])
    find(text="Who comes?.pdf", seconds=60)
    time.sleep(3)
    get = [b for b in parts(control_type="Button") if b.is_visible() and (b.element_info.name or "") in ("Download", "Accept")]
    say("offers:", [b.element_info.name for b in get])
    if get:
        get[-1].click_input()
    time.sleep(8)
    places = [f for f in pathlib.Path(os.environ["LOCALAPPDATA"]).glob("SZChat/**/received/groups/*/*") if f.is_file()] + list(downloads.iterdir())
    say("is now:", [f.name for f in places if f.is_file() and f.read_bytes() == real.read_bytes()], "in the chat:", [n for n in names() if "Who comes" in n][:3])
    shot("group")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
