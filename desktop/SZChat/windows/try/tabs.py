"""Folders in a linked app's tab: made there, moved to Chats by a friend's chat and back, searched, kept over a start, deleted.

tabs.py <new installer> <helper> <folder>"""

import pathlib

source = pathlib.Path(__file__).with_name("apps.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("the menu of the tab")')], "apps.py", "exec"))
import secrets
from peer import Peer
from pywinauto import Desktop
from screen import mouse


def rows():
    """The list at the left from top to bottom."""
    edge = screen.window().element_info.rectangle.left
    found = {}
    for w in parts(control_type="Button"):
        name, box = w.element_info.name or "", w.element_info.rectangle
        if w.is_visible() and 0 <= box.left - edge < 60 and box.width() > 200:
            found[box.top] = name
    return [found[top] for top in sorted(found)]


def on_row(name, button="right"):
    edge = screen.window().element_info.rectangle.left
    for w in parts(control_type="Button"):
        box = w.element_info.rectangle
        if name in (w.element_info.name or "") and w.is_visible() and 0 <= box.left - edge < 60 and box.width() > 200:
            mouse.click(button, (box.left + 90, (box.top + box.bottom) // 2))
            time.sleep(1)
            return
    raise TimeoutError(name)


def go(name):
    """The tab of that name, at the top."""
    top = screen.window().element_info.rectangle.top
    found = [w for w in parts() if (w.element_info.name or "").split(",")[0].startswith(name) and w.is_visible()
             and w.element_info.rectangle.width() < 260 and w.element_info.rectangle.top - top < 260
             and w.element_info.control_type in ("Button", "TabItem", "RadioButton", "CheckBox")]
    say("tab", name, [(w.element_info.control_type, w.element_info.name) for w in found][:3])
    found[0].click_input()
    time.sleep(1)


plain = click


def click(*what, **more):
    """A notification may lie over what is to be clicked."""
    until_ = time.time() + 20
    while time.time() < until_ and any("notification" in (w.window_text() or "").lower() for w in Desktop(backend="uia").windows()):
        time.sleep(0.5)
    return plain(*what, **more)


def told():
    return [n for n in names() if any(k in n for k in ("Added to", "Removed from", "Folders changed", "deleted", "Couldn", "moved to", "Choose at least", "no longer show"))]


def ticks(*wanted):
    for item in parts(control_type="ListItem"):
        if item.is_visible() and any(w in (item.element_info.name or "") for w in wanted):
            box = item.element_info.rectangle
            mouse.click("left", (box.left + 14, (box.top + box.bottom) // 2))
            time.sleep(0.4)


def listed():
    return [(w.element_info.name or "").replace("\n", " / ") for w in parts(control_type="ListItem") if w.is_visible()]


def enabled(name):
    return [w.is_enabled() for w in parts() if (w.element_info.automation_id or "").split(".")[-1] == name and w.is_visible()]


time.sleep(6)
for thread, title, text in (("second", "Harbour crew", "The gate opens at nine."), ("third", "New neighbours", "Dinner on Friday?")):
    app.thread(thread, title=title, group=True, can_reply=True, features=("photo", "quote", "react"))
    tell(text, thread, title)
bo = Peer(helper, work, "bo")
bo.ask("set_name", name="Bo Lindgren")
box = bo.sub("list")
asking = lambda d: [r for r in d.get("rows", []) + d.get("requests", []) for a in r.get("actions", []) if a.get("action") == "accept_request"]
click("addFriends")
click("friendsId")
keyboard.send_keys("^a")
screen.typed(bo.friends_id())
keyboard.send_keys("{ENTER}")
bo.ask("accept_request", conversation_id=asking(bo.wait(box, asking, 120))[-1]["conversation_id"])
time.sleep(4)
click("closeAdd")


@step("a new folder in the tab")
def _():
    go("Chats")
    say("Chats:", rows())
    go("Example Chat")
    say("the tab:", rows())
    shot("tab-before")
    click("manageFolders")
    time.sleep(1.2)
    say("offered:", listed(), told(), "can be saved without a chat:", enabled("saveFolder"))
    shot("new-folder")
    click("folderName")
    screen.typed("Trip")
    ticks("Weekend", "Harbour crew")
    time.sleep(0.5)
    shot("new-folder-ticked")
    say("can be saved now:", enabled("saveFolder"))
    click("saveFolder")
    time.sleep(1.5)
    say("the tab:", rows())
    shot("tab-with-folder")
    go("Chats")
    say("Chats:", rows())
    shot("chats-without-folder")


@step("a message in it, open, back")
def _():
    go("Example Chat")
    on_row("New neighbours", "left")
    tell("The ferry leaves at ten.", "second", "Harbour crew")
    time.sleep(6)
    say("the tab after a new message in the folder:", rows())
    shot("unread-in-folder")
    on_row("Trip", "left")
    say("in Trip:", rows())
    shot("in-trip")
    on_row("Example Chat", "left")
    say("one step back:", rows())
    shot("back-in-tab")


@step("search in the tab")
def _():
    click("search")
    screen.typed("Harbour")
    time.sleep(1.5)
    say("search finds:", rows())
    shot("search")
    keyboard.send_keys("^a{DEL}")
    time.sleep(1)


def into_trip():
    click(text="Add to folder", kind="MenuItem")
    time.sleep(1)
    say("folders offered:", listed())
    shot("picks")
    click(text="Trip", kind="ListItem")
    time.sleep(0.5)
    click("saveFolders")
    time.sleep(1.5)


@step("a friend's chat in it")
def _():
    go("Chats")
    on_row("Bo Lindgren")
    into_trip()
    say("told:", told(), "Chats:", rows())
    shot("mixed-in-chats")
    go("Example Chat")
    say("the tab:", rows())
    shot("mixed-tab")


@step("taken out again")
def _():
    go("Chats")
    on_row("Trip", "left")
    on_row("Bo Lindgren")
    into_trip()
    say("told:", told(), "there:", rows())
    shot("out-again")
    go("Chats")
    say("Chats:", rows())
    go("Example Chat")
    say("the tab:", rows())


@step("the next start")
def _():
    go("Chats")
    on_row("Bo Lindgren")
    click(text="Add to folder", kind="MenuItem")
    time.sleep(1)
    screen.typed("Site")
    time.sleep(0.6)
    click(text="New folder “Site”")
    time.sleep(1.5)
    subprocess.run([str(home / "SZ Chat.exe"), "--quit"], timeout=30)
    subprocess.run(["reg", "add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "/v", "AppsUseLightTheme", "/t", "REG_DWORD", "/d", "0", "/f"])
    time.sleep(5)
    subprocess.Popen([str(home / "SZ Chat.exe")], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    screen.window(60)
    began_, last = time.monotonic(), None
    while time.monotonic() - began_ < 10:
        now = rows()
        if now != last:
            say(round(time.monotonic() - began_, 1), "s after the window:", now)
            shot("start")
            last = now
    go("Example Chat")
    say("the tab:", rows())


@step("move, in the dark")
def _():
    shot("dark")
    on_row("Trip")
    click(text="Move…", kind="MenuItem")
    time.sleep(1)
    say("places:", listed())
    click(text="Site", kind="ListItem")
    time.sleep(0.5)
    shot("dark-move")
    keyboard.send_keys("{ESC}")
    time.sleep(1)


@step("deleted")
def _():
    on_row("Trip")
    say("menu:", [w.element_info.name for w in parts(control_type="MenuItem")])
    shot("folder-menu")
    click(text="Delete", kind="MenuItem")
    time.sleep(1)
    shot("delete-asked")
    [b for b in parts(control_type="Button") if b.element_info.name == "Delete"][-1].click_input()
    time.sleep(1)
    say("told:", told(), "the tab:", rows())
    shot("deleted")


@step("the assistant's window")
def _():
    go("Chats")
    print(screen.tree(60))
    shot("end")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
