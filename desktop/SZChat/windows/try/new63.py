"""What came with 63: missed calls, finding a picture for a folder, lists of languages with a search, the chooser's arrow, "Move" in the dark.

new63.py <published installer> <new installer> <helper> <folder>"""

import json
import pathlib

here = pathlib.Path(__file__)
source = here.with_name("agent.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('def speak(asked)')], str(here.with_name("agent.py")), "exec"))


def use(*tools):
    return {"choices": [{"finish_reason": "tool_calls", "message": {"role": "assistant", "content": None, "tool_calls": [
        {"id": f"c{len(spoken)}{n}", "type": "function", "function": {"name": name, "arguments": json.dumps(fields)}}
        for n, (name, fields) in enumerate(tools)]}}]}


def talked(asked):
    """What the model would say to the person."""
    talk = asked["messages"]
    since = next(n for n in range(len(talk) - 1, -1, -1) if talk[n]["role"] == "user")
    question, done = str(talk[since]["content"]), sum(m["role"] == "assistant" for m in talk[since + 1:])
    results = [str(m["content"]) for m in talk[since + 1:] if m["role"] == "tool"]
    spoken.append((question[-50:], done, results[-1][:600] if results else ""))
    if "page" in question and not done:
        return use(("web_page", {"address": "example.com"}))
    if "write" in question and done == 0:
        return use(("find_chats", {}))
    if "write" in question and done == 1:
        row = [c for c in json.loads(results[-1])["chats"]][0]
        return use(("write_message", {"chat": row["chat"], "text": question.split(":")[-1].strip()}))
    return {"choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": "That is done."}}]}


def speak(asked):
    """What the model would say to the search for a picture."""
    if not asked.get("response_format"):
        return talked(asked)
    form = asked.get("response_format", {}).get("json_schema", {}).get("name")
    pictures = sum("image_url" in str(part.get("type")) for part in asked["messages"][-1]["content"]) if isinstance(asked["messages"][-1]["content"], list) else 0
    spoken.append((form, pictures))
    said = {"search": "sailing boat icon", "site": ""} if form == "picture_search" else {"fitting": [
        {"number": n, "left": 0, "top": 0, "right": 1000, "bottom": 1000, "symbol": False, "background": "Keep"} for n in range(1, min(pictures, 3) + 1)]}
    return {"choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": json.dumps(said)}}]}


def rows():
    edge = screen.window().element_info.rectangle.left
    return [w.element_info.name for w in parts(control_type="Button") if w.is_visible() and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200]


def listed():
    return [(w.element_info.name or "").replace("\n", " / ") for w in parts(control_type="ListItem") if w.is_visible()]


def menu_of(name):
    edge = screen.window().element_info.rectangle.left
    row = [w for w in parts(control_type="Button") if name in (w.element_info.name or "") and w.is_visible() and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200][0]
    row.click_input(button="right", coords=(90, 20))
    time.sleep(1)


def missed(turn):
    call = bo.ask("call_start", conversation_id=chat)["call_id"]
    until_, heard_ = time.monotonic() + 20, []
    while not screen.windows() and time.monotonic() < until_ and not heard_:
        heard_ = [n.strip() for n in screen.notices() if "all" in n and "Missed" not in n]
    if heard_:
        say(turn, "rings in a notification:", heard_)
        shot("ringing-closed")
        until_ = time.monotonic() + 3
    while time.monotonic() < until_ and not heard_ and not (screen.windows() and [b for b in parts(control_type="Button") if b.element_info.name == "Answer"]):
        time.sleep(0.2)
    say(turn, "rings:", time.monotonic() < until_)
    time.sleep(1)
    bo.ask("call_end", call_id=call)
    kept, until_ = [], time.monotonic() + 8
    while time.monotonic() < until_:
        now = [n.strip() for n in screen.notices()]
        if now and now != kept:
            kept = now
            say(turn, "notification:", kept)
        time.sleep(0.3)


@step("update button")
def _():
    keyboard.send_keys("{ESC}")
    time.sleep(1)
    click("menu")
    time.sleep(1)
    button_ = lambda: [w for w in parts(control_type="Button") if w.is_visible() and any(k in (w.element_info.name or "") for k in ("update", "Up to date", "Checking", "Downloading"))]
    say("update button:", [w.element_info.name for w in button_()])
    if button_():
        button_()[0].click_input()
        for _ in range(12):
            time.sleep(1)
            say("then:", [w.element_info.name for w in button_()], [n for n in names() if "verification" in n or "Couldn’t" in n])
            if not any("Checking" in w.element_info.name for w in button_()):
                break
    shot("update")


@step("missed calls")
def _():
    bo.ask("call_poll")
    screen.chat("Bo Lindgren")
    time.sleep(3)
    missed("chat open,")
    say("in the chat:", [n for n in names() if "issed" in n], "list:", rows())
    shot("missed-in-chat")
    screen.window().close()
    time.sleep(2)
    missed("window closed,")
    shot("missed-notification")
    start()
    time.sleep(2)
    say("list:", rows())
    screen.chat("Bo Lindgren")
    time.sleep(1.5)
    say("in the chat:", [n for n in names() if "issed" in n])
    shot("missed-twice")


@step("find a picture")
def _():
    stand_in()
    click("manageFolders")
    time.sleep(1)
    click("folderName")
    typed("Boats")
    click("folderPicture")
    time.sleep(1)
    shot("picture-dialog")
    say("dialog:", [n for n in names() if n][-40:])
    click(text="Find or generate a picture")
    time.sleep(1)
    shot("find-page")
    click("findPicture")
    time.sleep(1)
    if there("pictureKey"):
        typed("not-a-real-key")
        click("saveKey")
        time.sleep(1)
    began_ = time.monotonic()
    while time.monotonic() - began_ < 45 and not any(w.is_enabled() for w in there("useMade")):
        time.sleep(0.5)
    time.sleep(1)
    say("found after", round(time.monotonic() - began_, 1), "s; asked:", spoken, [n for n in names() if "picture" in n.lower()][:12])
    shot("found")
    click("useMade")
    time.sleep(1)
    shot("used")
    click("saveFolder")
    time.sleep(2)
    say("list:", rows())
    shot("folder-with-found-picture")


@step("languages")
def _():
    click("menu")
    click("translationSettings")
    time.sleep(1)
    if not there("translateTo"):
        click("translateMessages")
        time.sleep(0.6)
    shot("translation")
    combo = find("translateTo")
    box = combo.element_info.rectangle
    screen.mouse.click("left", (box.right - 14, (box.top + box.bottom) // 2))
    time.sleep(1)
    shot("my-language-first")
    say("first opening:", len(listed()), listed()[:3], "search field:", bool([w for w in parts(control_type="Edit") if w.is_visible()]))
    typed("ital")
    time.sleep(0.7)
    say("after typing ital:", listed())
    shot("my-language-ital")
    keyboard.send_keys("{ESC}")
    time.sleep(0.6)
    shot("never")
    field = [w for w in parts(control_type="Edit") if w.is_visible() and w.element_info.name == "Search languages"]
    say("search above Never translate:", len(field))
    if field:
        field[-1].click_input()
        typed("span")
        time.sleep(0.7)
        say("after typing span:", listed())
        shot("never-span")
    keyboard.send_keys("{ESC}")
    time.sleep(0.5)
    keyboard.send_keys("{ESC}")


@step("the assistant's chooser, and Move in the dark")
def _():
    click("assistant")
    time.sleep(1.5)
    shot("chooser")
    menu_of("Bo Lindgren")
    click(text="Add to folder", kind="MenuItem")
    time.sleep(1)
    typed("Work")
    time.sleep(0.6)
    click(text="New folder “Work”")
    time.sleep(1.5)
    leave()
    subprocess.run(["reg", "add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "/v", "AppsUseLightTheme", "/t", "REG_DWORD", "/d", "0", "/f"])
    start()
    time.sleep(3)
    menu_of("Work")
    click(text="Move to folder…", kind="MenuItem")
    time.sleep(1)
    say("places:", listed())
    click(text="Boats", kind="ListItem")
    time.sleep(0.5)
    shot("dark-move")
    keyboard.send_keys("{ESC}")
    time.sleep(0.6)
    click("assistant")
    time.sleep(1.5)
    shot("dark-chooser")
    click("assistant")


def ask(text, seconds=20):
    field = [w for w in parts() if w.element_info.name == "Message the assistant" and w.is_visible()][0]
    field.click_input()
    typed(text)
    before_ = len([n for n in names() if n == "That is done."])
    keyboard.send_keys("{ENTER}")
    until_ = time.monotonic() + seconds
    while time.monotonic() < until_ and not there("assistantQuestion") and len([n for n in names() if n == "That is done."]) == before_:
        time.sleep(0.3)
    time.sleep(1)


def told():
    return [n for n in names() if any(k in n for k in ("Sent to", "soon as", "Not sent", "example", "Example", "Read "))]


@step("the assistant reads a page and writes a message")
def _():
    click("assistant")
    time.sleep(1)
    ask("Read the page example.com")
    say("page:", told(), spoken[-1])
    shot("page")
    for away in (False, True):
        if away:
            bo.stop()
            time.sleep(4)
        ask("Please write to my friend: Harbour at nine" + (" again" if away else ""))
        say("card:", [w.element_info.name for w in there("assistantQuestion")], [b.element_info.name for b in parts(control_type="Button") if (b.element_info.automation_id or "").split(".")[-1] in ("assistantNo", "assistantYes", "assistantAlways")])
        shot("card-away" if away else "card")
        click("assistantYes")
        time.sleep(8)
        say("told:", told(), spoken[-1])
        shot("sent-away" if away else "sent")
        if not away:
            view = bo.ask("open_conversation", conversation_id=chat)["subscription"]
            time.sleep(1)
            say("Bo has it:", "Harbour at nine" in json.dumps(bo.views.get(view, {})))


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
