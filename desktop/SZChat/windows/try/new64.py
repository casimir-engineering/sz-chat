"""What came with 64: photos that come by themselves, storage, pictures by the Assistant, a call missed while SZ Chat was
closed, a reply typed after a hard end, and typing and "Read" if they are on.

new64.py <published installer> <new installer> <helper> <folder>"""

import json
import pathlib

here = pathlib.Path(__file__)
source = here.with_name("agent.py").read_text(encoding="utf-8")
source = source[:source.index('def speak(asked)')].replace('"translate.py", "exec"', '"translate.py", "exec"').replace(
    """source[:source.index('@step("menu")')]""", """source[:source.index('@step("menu")')].replace('Peer(helper, work, "bo")', 'Peer(helper, work, "bo", ["files.auto"])')""")
exec(compile(source, str(here.with_name("agent.py")), "exec"))


def speak(asked):
    """What the model would say to the person."""
    talk = asked["messages"]
    since = next(n for n in range(len(talk) - 1, -1, -1) if talk[n]["role"] == "user")
    question, done = str(talk[since]["content"]), sum(m["role"] == "assistant" for m in talk[since + 1:])
    results = [str(m["content"]) for m in talk[since + 1:] if m["role"] == "tool"]
    spoken.append((question[-50:], done, results[-1][:600] if results else ""))
    if done == 0:
        return use(("list_folders", {}))
    if done == 1:
        found = json.loads(results[-1])["folders"][0]
        ref = next((v for k, v in found.items() if isinstance(v, str) and k != "name"), found["name"])
        return use(("folder_picture", {"folder": ref, "website": "wikipedia.org"} if "website" in question else {"folder": ref, "icon": "Camera", "color": "Orange"}))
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



def give(name, data):
    real = work / ("give-" + name)
    real.write_bytes(data)
    bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="", attachments=[{"path": str(real), "display_name": name}])


def right():
    """What is written in the chat itself."""
    edge = screen.window().element_info.rectangle.left
    return [w.element_info.name for w in parts() if w.is_visible() and w.element_info.name and w.element_info.rectangle.left > edge + 345 and w.element_info.rectangle.top > 110]


def picture(dot, ground):
    import io
    data = io.BytesIO()
    screen.photo(dot, ground, 420).save(data, "JPEG", quality=90)
    return data.getvalue()


@step("a photo comes by itself")
def _():
    screen.chat("Bo Lindgren")
    time.sleep(2)
    give("harbour.jpg", picture((230, 80, 40), (30, 90, 160)))
    say("on the screen without a click:", screen.shows((230, 80, 40), (30, 90, 160), 25), right())
    shot("photo")
    left = screen.window().element_info.rectangle
    spot = [w for w in parts() if w.is_visible() and "harbour" in (w.element_info.name or "").lower()]
    say("photo is named:", [(w.element_info.control_type, w.element_info.name[:90]) for w in spot])
    if spot:
        spot[0].click_input()
        time.sleep(2)
        shot("photo-open")
        say("after a click:", [w.window_text() for w in screen.windows()], [n for n in names() if n][:10])
        keyboard.send_keys("{ESC}")
        time.sleep(1)


@step("a video comes by itself")
def _():
    import imageio_ffmpeg
    clip = work / "clip.mp4"
    subprocess.run([imageio_ffmpeg.get_ffmpeg_exe(), "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=15:duration=3", "-pix_fmt", "yuv420p", str(clip)], check=True)
    give("walk.mp4", clip.read_bytes())
    time.sleep(12)
    say("video:", right())
    shot("video")


@step("a document still asks")
def _():
    give("plan.pdf", secrets.token_bytes(60_000))
    time.sleep(6)
    say("document:", right()[-10:])
    shot("document")


@step("photos and files")
def _():
    click("menu")
    time.sleep(1)
    click("filesSettings")
    time.sleep(3)
    shot("files")
    say("window:", [n for n in names() if n][:40])
    tile = [w for w in parts(control_type="Button") if (w.element_info.automation_id or "").split(".")[-1].startswith("storage-")]
    tile[0].click_input()
    time.sleep(1.5)
    shot("delete-question")
    say("question:", [n for n in names() if n][:16])
    yes = [w for w in parts(control_type="Button") if w.is_visible() and (w.element_info.name or "").startswith("Delete ") and "photos" not in w.element_info.name]
    say("button:", [w.element_info.name for w in yes])
    yes[-1].click_input()
    time.sleep(4)
    say("result:", [w.element_info.name for w in there("storageResult")])
    shot("deleted")
    click("closeFiles")
    time.sleep(1)
    screen.chat("Bo Lindgren")
    time.sleep(2)
    say("chat afterwards:", right())
    shot("chat-after-delete")
    again = [w for w in parts(control_type="Button") if w.is_visible() and "again" in (w.element_info.name or "").lower()]
    if again:
        again[0].click_input()
        say("the photo is back:", screen.shows((230, 80, 40), (30, 90, 160), 20), right())
        shot("got-again")


@step("a folder's picture while renaming, and by the Assistant")
def _():
    stand_in()
    click("manageFolders")
    time.sleep(1)
    click("folderName")
    typed("Boats")
    click("saveFolder")
    time.sleep(2)
    menu_of("Boats")
    click(text="Rename", kind="MenuItem")
    time.sleep(1.5)
    shot("rename")
    say("rename:", [n for n in names() if n][:14])
    keyboard.send_keys("{ESC}")
    time.sleep(1)
    click("assistant")
    time.sleep(1.5)
    if not there("assistantAgentName"):
        click("assistantSettings")
    find("assistantAgentName")
    click("assistantEnterKey")
    time.sleep(1)
    find("pictureKey")
    typed("not-a-real-key")
    click("saveKey")
    time.sleep(1.5)
    click("assistantSettingsSave")
    time.sleep(1.5)
    ask("Please give it an icon")
    say("icon:", [n for n in names() if "picture" in n.lower() or "Undo" in n], spoken[-1])
    shot("assistant-icon")
    say("folders:", [r for q, d, r in spoken if d == 1][-1:])
    ask("Please take the logo of the website", 5)
    say("asks first:", [w.element_info.name for w in there("assistantQuestion")], [b.element_info.name for b in parts(control_type="Button") if (b.element_info.automation_id or "").split(".")[-1] in ("assistantNo", "assistantYes", "assistantAlways")])
    shot("assistant-website")
    if there("assistantYes"):
        click("assistantYes")
        time.sleep(15)
    say("logo:", [n for n in names() if "picture" in n.lower() or "Undo" in n], spoken[-1])
    shot("assistant-logo")


@step("a call while SZ Chat is closed")
def _():
    leave()
    say("quit:", not screen.windows())
    try:
        call = bo.ask("call_start", conversation_id=chat)["call_id"]
        time.sleep(12)
        bo.ask("call_end", call_id=call)
    except AssertionError as error:
        say("Bo's app says:", str(error)[:300])
    time.sleep(3)
    began_ = time.monotonic()
    start()
    kept = []
    while time.monotonic() - began_ < 40:
        now = [n.strip() for n in screen.notices()]
        if now != kept:
            kept = now
            say(round(time.monotonic() - began_, 1), "s after the start:", kept)
            shot("missed-while-closed")
        time.sleep(0.5)
    say("list:", rows())
    screen.chat("Bo Lindgren")
    time.sleep(2)
    say("in the chat:", [n for n in right() if "call" in n])
    shot("missed-in-chat")


@step("a reply after a hard end")
def _():
    view = bo.ask("open_conversation", conversation_id=chat)["subscription"]
    for ended in (False, True):
        word = "Tea" if ended else "Milk"
        if screen.windows():
            screen.window().close()
        time.sleep(10)
        write(f"What with {word}?")
        toast = screen.toast(f"What with {word}")
        field = toast.descendants(control_type="Edit")[0]
        field.click_input()
        time.sleep(1)
        typed(word + " please")
        time.sleep(0.6)
        say("typed:", field.get_value())
        if ended:
            for one in ("SZ Chat.exe", ):
                subprocess.run(["taskkill", "/F", "/IM", one], capture_output=True)
            time.sleep(1)
        shot("reply-typed")
        [w for w in toast.descendants(control_type="Button") if w.element_info.name == "Send"][0].click_input()
        time.sleep(20 if ended else 4)
        try:
            bo.wait(view, lambda d: word + " please" in json.dumps(d), 12)
            has = True
        except TimeoutError:
            has = False
        say("ended hard:" if ended else "running:", "Bo has it:", has, "on the screen:", [n for n in names() if "reply" in n.lower() or "please" in n] if screen.windows() else "no window")
        shot("reply-sent")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
