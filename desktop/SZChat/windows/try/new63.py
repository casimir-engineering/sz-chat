"""What came with 63: missed calls, finding a picture for a folder, lists of languages with a search, the chooser's arrow, "Move" in the dark.

new63.py <published installer> <new installer> <helper> <folder>"""

import json
import pathlib

here = pathlib.Path(__file__)
source = here.with_name("agent.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('def speak(asked)')], str(here.with_name("agent.py")), "exec"))


def speak(asked):
    """What the model would say to the search for a picture."""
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
    until_ = time.monotonic() + 20
    while time.monotonic() < until_ and not [b for b in parts(control_type="Button") if b.element_info.name == "Answer"]:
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
    there("generatedPictures") and click("generatedPictures")
    for name in ("Find or generate", "Find", "Generate", "From a description"):
        tab = [w for w in parts(control_type="TabItem") + parts(control_type="Button") if w.is_visible() and w.element_info.name == name]
        if tab and not there("findPicture"):
            tab[0].click_input()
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


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
