"""What came with 66: what each agent may do, searching without asking, the mark of a folder, a linked chat without
messages (in book.py), and names with signs that a font doesn't have.

new66.py <published installer> <new installer> <helper> <folder>"""

import json
import pathlib

here = pathlib.Path(__file__)
source = here.with_name("agent.py").read_text(encoding="utf-8")
source = source[:source.index('def speak(asked)')].replace('"translate.py", "exec"', '"translate.py", "exec"').replace(
    """source[:source.index('@step("menu")')]""", """source[:source.index('@step("menu")')].replace('Peer(helper, work, "bo")', 'Peer(helper, work, "bo", ["files.auto"])')""")
exec(compile(source, str(here.with_name("agent.py")), "exec"))


looked = []


def speak(asked):
    """What the model would say to the person."""
    talk = asked["messages"]
    since = next(n for n in range(len(talk) - 1, -1, -1) if talk[n]["role"] == "user")
    said = talk[since]["content"]
    pictures = [p for p in said if p.get("type") == "image_url"] if isinstance(said, list) else []
    said = " ".join(p.get("text", "") for p in said if p.get("type") == "text") if isinstance(said, list) else str(said)
    looked.append([len(p["image_url"]["url"]) for p in pictures])
    question, done = said, sum(m["role"] == "assistant" for m in talk[since + 1:])
    results = [str(m["content"]) for m in talk[since + 1:] if m["role"] == "tool"]
    spoken.append((question[-50:], done, results[-1][:600] if results else "", sorted(t["function"]["name"] for t in asked.get("tools", []))))
    if "Search" in question and done == 0:
        return use(("web_search", {"words": "harbour ferry times"}))
    if "icon" in question and done == 0:
        return use(("list_folders", {}))
    if "icon" in question and done == 1:
        found = json.loads(results[-1])["folders"][0]
        ref = next((v for k, v in found.items() if isinstance(v, str) and k != "name"), found["name"])
        return use(("folder_picture", {"folder": ref, "icon": "Camera", "color": "Orange"}))
    return {"choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": "That is done."}}]}


def rows():
    edge = screen.window().element_info.rectangle.left
    return [w.element_info.name for w in parts(control_type="Button") if w.is_visible() and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200]


def menu_of(name):
    edge = screen.window().element_info.rectangle.left
    row = [w for w in parts(control_type="Button") if name in (w.element_info.name or "") and w.is_visible() and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200][0]
    row.click_input(button="right", coords=(90, 20))
    time.sleep(1)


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



def right():
    edge = screen.window().element_info.rectangle.left
    return [w.element_info.name for w in parts() if w.is_visible() and w.element_info.name and w.element_info.rectangle.left > edge + 345 and w.element_info.rectangle.top > 110]


def write(text):
    bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text=text)


def switches():
    return {(w.element_info.automation_id or "").split("assistantCan-")[-1]: bool(w.get_toggle_state()) for w in parts(control_type="CheckBox") if "assistantCan-" in (w.element_info.automation_id or "")}


def buttons():
    return [b.element_info.name for b in parts(control_type="Button") if (b.element_info.automation_id or "").split(".")[-1] in ("assistantNo", "assistantYes", "assistantAlways")]


@step("the mark of a folder")
def _():
    stand_in()
    click("manageFolders")
    time.sleep(1)
    click("folderName")
    typed("Boats")
    click("saveFolder")
    time.sleep(2)
    click("assistant")
    time.sleep(1.5)
    if not there("assistantAgentName"):
        click("assistantSettings")
    find("assistantAgentName")
    shot("settings")
    say("switches:", switches())
    click("assistantEnterKey")
    time.sleep(1)
    typed_ = find("pictureKey")
    typed("not-a-real-key")
    click("saveKey")
    time.sleep(1.5)
    click("assistantSettingsSave")
    time.sleep(1.5)
    shot("welcome")
    ask("Please give it an icon")
    time.sleep(2)
    shot("mark")
    say("rows:", rows())
    menu_of("Boats")
    click(text="Pin to top", kind="MenuItem")
    time.sleep(1.5)
    screen.window().set_focus()
    row = [w for w in parts(control_type="Button") if "Boats" in (w.element_info.name or "") and w.is_visible()][0]
    row.click_input()
    time.sleep(1.5)
    shot("folder-open")
    keyboard.send_keys("{ESC}")
    time.sleep(1)


def field():
    return [w for w in parts() if w.element_info.name == "Message the assistant" and w.is_visible()]


def paste_picture():
    file = work / "clip.png"
    screen.photo("red", "navy", 420).save(file)
    subprocess.run(["powershell", "-STA", "-NoProfile", "-Command", "Add-Type -AssemblyName System.Windows.Forms, System.Drawing; "
                    "[Windows.Forms.Clipboard]::SetImage([Drawing.Image]::FromFile($env:CLIP))"], env=dict(os.environ, CLIP=str(file)), check=True)


@step("a picture for the Assistant")
def _():
    if not field():
        click("assistant")
        time.sleep(1)
    paste_picture()
    field()[0].click_input()
    keyboard.send_keys("^v")
    time.sleep(2)
    say("waiting to be sent:", len(there("assistantPending")), len(there("assistantDropPicture")))
    shot("picture-pasted")
    click("assistantDropPicture")
    time.sleep(1)
    say("removed:", len(there("assistantPending")))
    field()[0].click_input()
    keyboard.send_keys("^v")
    time.sleep(2)
    ask("What is on this picture?")
    say("the model got pictures of the size:", looked[-1], "in the talk:", len(there("assistantSentPicture")))
    shot("picture-sent")
    click("assistantSentPicture")
    time.sleep(1)
    shot("picture-large")
    click("assistantLookClose")
    time.sleep(1)


@step("searching without asking")
def _():
    if not [w for w in parts() if w.element_info.name == "Message the assistant" and w.is_visible()]:
        click("assistant")
        time.sleep(1)
    ask("Search for ferry times")
    say("asks:", [w.element_info.name for w in there("assistantQuestion")], buttons(), [n for n in names() if "Always search" in n])
    shot("search-question")
    click("assistantAlways")
    time.sleep(12)
    ask("Search for ferry times again", 15)
    say("a second time it asks:", [w.element_info.name for w in there("assistantQuestion")], [n for n in names() if "earch" in n][-3:])
    shot("search-again")


@step("switched off, also after a restart")
def _():
    click("assistantSettings")
    find("assistantAgentName")
    shot("settings-always")
    for key in ("web", "sort"):
        box_ = [w for w in parts(control_type="CheckBox") if (w.element_info.automation_id or "").endswith("assistantCan-" + key)][0]
        box_.click_input()
        time.sleep(0.5)
    say("now:", switches())
    click("assistantSettingsSave")
    time.sleep(1.5)
    leave()
    start()
    time.sleep(3)
    click("assistant")
    time.sleep(1.5)
    shot("after-restart")
    ask("Please give it an icon")
    say("tools offered:", spoken[-1][3], "answer to it:", spoken[-1][2][:300])
    shot("switched-off")
    click("assistantSettings")
    find("assistantAgentName")
    say("after a restart:", switches())
    keyboard.send_keys("{ESC}")
    time.sleep(1)


@step("in the dark")
def _():
    leave()
    subprocess.run(["reg", "add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "/v", "AppsUseLightTheme", "/t", "REG_DWORD", "/d", "0", "/f"])
    start()
    time.sleep(3)
    shot("dark")


@step("an album")
def _():
    files = []
    for number, (dot, ground) in enumerate((("red", "navy"), ("white", "darkgreen"), ("black", "orange"))):
        file = work / f"album-{number}.jpg"
        screen.photo(dot, ground, 420).save(file, quality=90)
        files.append({"path": str(file), "display_name": f"IMG_{number}.jpg"})
    bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="Three from the harbour", attachments=files)
    screen.chat("Bo Lindgren")
    time.sleep(12)
    say("in the chat:", right())
    shot("album")


@step("names with signs a font does not have")
def _():
    write("Hello")
    screen.chat("Bo Lindgren")
    for number, name in enumerate(("Mira \uf8ff", "Theo \U0001fac8", "Ines \ue415", "Sun \u2600\ufe0f \U0001f600")):
        bo.ask("set_name", name=name)
        time.sleep(5)
        say(ascii(name), ascii(rows()))
        shot(f"name-{number}")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
