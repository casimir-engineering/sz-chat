"""What came with 53: putting a chat into folders, what can be done with a folder, unread chats first, and translated quotes.

folders.py <published installer> <new installer> <helper> <folder>"""

import pathlib

source = pathlib.Path(__file__).with_name("translate.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("menu")')], "translate.py", "exec"))
from pywinauto import Desktop
from screen import mouse

chat_of = {"Bo Lindgren": (bo, chat)}
for name in ("Cy Morgan", "Dora Quist"):
    peer = Peer(helper, work, name.split()[0])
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


def tell(name, text):
    peer, key = chat_of[name]
    peer.ask("send_message", conversation_id=key, client_token=secrets.token_hex(16), text=text)
    time.sleep(2)


def rows():
    """The list at the left from top to bottom, by the first words of each row."""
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
            time.sleep(0.8)
            return
    print(screen.tree())
    raise TimeoutError(name)


def told():
    return [n for n in names() if any(k in n for k in ("Added to", "Removed from", "Folders changed", "deleted", "Couldn", "chats first"))]


def folders():
    return [r for r in rows() if "Work" in r or "Site" in r]


@step("add to a new folder")
def _():
    on_row("Bo Lindgren")
    shot("row-menu")
    click(text="Add to folder", kind="MenuItem")
    time.sleep(1)
    shot("no-folder-yet")
    typed("Work")
    time.sleep(0.6)
    shot("new-name")
    click(text="New folder “Work”")
    time.sleep(1.5)
    say("told:", told(), "folders:", folders())
    shot("added")


@step("add by its row, Undo")
def _():
    on_row("Cy Morgan")
    click(text="Add to folder", kind="MenuItem")
    time.sleep(1)
    click(text="Work", kind="ListItem")
    shot("ticked")
    click("saveFolders")
    time.sleep(1)
    say("told:", told(), "folders:", folders())
    shot("told")
    click("noticeAction")
    time.sleep(1.5)
    say("after Undo:", folders())


@step("pin, rename")
def _():
    on_row("Work")
    shot("folder-menu")
    click(text="Pin to top", kind="MenuItem")
    time.sleep(1)
    say("pinned:", rows())
    on_row("Work")
    click(text="Rename", kind="MenuItem")
    time.sleep(1)
    keyboard.send_keys("^a")
    typed("Site")
    shot("rename")
    click("saveRename")
    time.sleep(1.5)
    say("renamed:", folders())


def delete():
    on_row("Site")
    click(text="Delete", kind="MenuItem")
    time.sleep(1)
    shot("delete-asked")
    [b for b in parts(control_type="Button") if b.element_info.name == "Delete"][-1].click_input()
    time.sleep(0.8)


@step("delete, Undo")
def _():
    delete()
    say("told:", told(), "folders:", folders())
    shot("deleted")
    click("noticeAction")
    time.sleep(1.5)
    say("after Undo:", folders())


@step("delete, and close the app at once")
def _():
    delete()
    leave()
    start()
    time.sleep(3)
    say("after the next start:", folders(), told(), rows())
    shot("next-start")
    leave()
    start()
    time.sleep(3)
    say("after one more start:", folders(), rows())


@step("unread first")
def _():
    for name in chat_of:
        screen.chat(name)
    screen.chat("Bo Lindgren")
    tell("Dora Quist", "First, still unread")
    tell("Cy Morgan", "Second")
    screen.chat("Cy Morgan")
    time.sleep(1)
    say("newest first:", rows())
    click("sortChats")
    time.sleep(1)
    say("unread first:", rows(), told())
    shot("unread-first")
    screen.chat("Dora Quist")
    time.sleep(1.5)
    say("just read, in place:", rows())
    subprocess.Popen(["notepad.exe"])
    time.sleep(3)
    say("another window in front:", rows())
    shot("sorted-anew")
    subprocess.run(["taskkill", "/IM", "notepad.exe", "/F"], stdout=subprocess.DEVNULL)
    time.sleep(1)
    leave()
    start()
    say("after a start:", find("sortChats").element_info.name)
    click("sortChats")


@step("a translated quote")
def _():
    screen.chat("Bo Lindgren")
    write(SENTENCE)
    bubble("Das Wetter")
    time.sleep(1)
    translate("Das Wetter")
    time.sleep(1.5)
    ask = [b for b in parts(control_type="Button") if b.element_info.name == "Translate"]
    if ask:
        ask[-1].click_input()
    say("translated:", until(ENDS, 60))
    time.sleep(1)
    bubble("The weather").click_input(button="right", coords=(12, 8))
    time.sleep(0.8)
    click(text="Reply", kind="MenuItem")
    time.sleep(1)
    say("above the text field:", [n for n in names() if "weather" in n.lower() or "Wetter" in n])
    shot("answering")
    typed("Then bring a hat")
    keyboard.send_keys("{ENTER}")
    view = bo.ask("open_conversation", conversation_id=chat)["subscription"]
    seen = bo.wait(view, lambda d: "Then bring a hat" in str(d), 30)
    say("Bo reads:", [str(i.get("segments")) for i in bo.views[view]["items"] if "Then bring a hat" in str(i)][-1:])
    time.sleep(2)
    say("in the chat:", [n for n in names() if "weather" in n.lower() or "Wetter" in n])
    shot("answered")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
