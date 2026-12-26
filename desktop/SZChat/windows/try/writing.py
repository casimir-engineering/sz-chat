"""What I write, in the other person's language: the button, the question, Undo, typing on, another language, a restart, sending.
And only messages with Chinese characters are translated, until that is switched off.

writing.py <new installer> <helper> <folder> [scale]"""

import os
import pathlib
import subprocess
import sys

scale = sys.argv[4] if len(sys.argv) > 4 else ""
if scale:
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-DisplayResolution -Width 1920 -Height 1080 -Force"])
    os.environ["QT_SCALE_FACTOR"] = scale
sys.argv = [sys.argv[0], sys.argv[1], *sys.argv[1:4]]
source = pathlib.Path(__file__).with_name("translate.py").read_text(encoding="utf-8")
exec(compile(source[source.index("import os"):source.index('@step("menu")')], "translate.py", "exec"))
WORDS = "We meet at the ferry at 10 tomorrow."


def field():
    return value("composer")


def strip():
    return [(w.element_info.name, "off" if not w.is_enabled() else "") for n in ("writingLanguage", "writingDoubt", "writingUndo") for w in there(n)]


def button():
    return [w.element_info.name for w in there("translateWriting")]


def wait(check, seconds=40):
    began = time.monotonic()
    while time.monotonic() - began < seconds:
        if check():
            return round(time.monotonic() - began, 1)
        time.sleep(0.1)
    return None


def fill(text):
    click("composer")
    keyboard.send_keys("^a{DELETE}")
    typed(text)
    time.sleep(0.6)


def answer():
    """The question in front, and its yes."""
    time.sleep(1.2)
    shot("question")
    yes = [b for b in parts(control_type="Button") if b.element_info.name == "Translate" and b.is_visible() and (b.element_info.automation_id or "").split(".")[-1] not in ("translateWriting",)]
    say("asks:", [n for n in names() if "server" in n or "what you write" in n.lower()], "answers:", len(yes))
    if yes:
        yes[-1].click_input()


@step("the button and the question")
def _():
    write(SENTENCE)
    bubble("Das Wetter")
    say("empty field, button:", button())
    fill("123")
    say("only numbers, button:", button())
    fill(WORDS)
    say("words, button:", button())
    shot("button")
    click("translateWriting")
    answer()
    say("translated after:", wait(lambda: field() != WORDS), "field:", field(), "strip:", strip(), "button:", button())
    shot("translated")


@step("undo")
def _():
    click("writingUndo")
    time.sleep(0.5)
    say("Undo gives back:", field() == WORDS, "strip:", strip(), "button:", button())
    click("translateWriting")
    say("again without a question, after:", wait(lambda: field() != WORDS), field())
    click("composer")
    keyboard.send_keys("^z")
    time.sleep(0.5)
    say("Ctrl+Z gives back:", field() == WORDS, field(), "strip:", strip())


@step("typing on")
def _():
    fill(WORDS)
    click("translateWriting")
    typed(" Bring water.")
    time.sleep(8)
    say("stays what I typed:", field() == WORDS + " Bring water.", field(), "strip:", strip(), "button:", button())
    shot("typed-on")


@step("another language")
def _():
    fill(WORDS)
    there("translateWriting")[0].click_input(button="right")
    time.sleep(1)
    shot("languages")
    keyboard.send_keys("French{ENTER}")
    say("after:", wait(lambda: field() != WORDS), field(), strip())
    before = field()
    click("writingLanguage")
    time.sleep(1)
    shot("languages-strip")
    keyboard.send_keys("Simplified{ENTER}")
    say("after:", wait(lambda: field() != before), field(), strip())
    shot("chinese")


@step("another chat meanwhile")
def _():
    cy = Peer(helper, work, "cy")
    cy.ask("set_name", name="Cy Marlow")
    box = cy.sub("list")
    click("addFriends")
    click("friendsId")
    paste(cy.friends_id())
    keyboard.send_keys("{ENTER}")
    cy.ask("accept_request", conversation_id=asking(cy.wait(box, asking, 120))[-1]["conversation_id"])
    time.sleep(4)
    click("closeAdd")
    screen.chat("Bo Lindgren")
    time.sleep(3)  # The list has its new order by then.
    screen.chat("Bo Lindgren")
    fill(WORDS)
    click("translateWriting")
    screen.chat("Cy Marlow")
    time.sleep(8)
    shot("other-chat")
    say("over the other chat:", [w.window_text() for w in screen.windows()], "field:", repr(field()), "strip:", strip())
    screen.chat("Bo Lindgren")
    time.sleep(1)
    say("back:", field(), strip())
    cy.stop()


@step("a restart")
def _():
    before = field()
    leave()
    start()
    screen.chat("Bo Lindgren")
    time.sleep(1)
    say("still there:", field() == before, strip())
    shot("restarted")
    click("writingUndo")
    time.sleep(0.5)
    say("Undo after the restart:", field() == WORDS)


@step("sent")
def _():
    click("translateWriting")
    wait(lambda: field() != WORDS)
    sent = field()
    view = bo.ask("open_conversation", conversation_id=chat)["subscription"]
    click("composer")
    keyboard.send_keys("{ENTER}")
    bo.wait(view, lambda v: any(i.get("text") == sent for i in v["items"]), 30)
    say("sent and with Bo:", sent, "field:", repr(field()), "strip:", strip())


@step("only Chinese")
def _():
    if there("translateTurn"):
        click("translateTurn")
        time.sleep(3)
    write("Wir haben morgen ein Fest im Garten.")
    bubble("Wir haben")
    say("German, bar:", [w.element_info.name for w in there("translateTurn")])
    write("明天下午三点我们在仓库门口见面。")
    time.sleep(3)
    say("Chinese, bar:", [w.element_info.name for w in there("translateTurn")])
    shot("chinese-bar")
    click("translateTurn")
    say("Chinese:", until(["three", "3 p", "3:00", "warehouse"], 40))
    say("German stays:", [n for n in names() if "Fest im Garten" in n or "party" in n.lower()][:3])
    shot("only-chinese")
    click("menu")
    time.sleep(1.5)
    click("translationSettings")
    time.sleep(2)
    shot("settings")
    say("switches:", [(w.element_info.name, w.get_toggle_state()) for n in ("translateChinese", "translateWritingOn") for w in there(n)])
    click("translateChinese")
    click("translateWritingOn")
    click("saveTranslation")
    time.sleep(2)
    screen.chat("Bo Lindgren")
    say("switched off, German:", until(["party", "festival", "celebration"], 40))
    fill(WORDS)
    say("button:", button())


bo.stop()
say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
