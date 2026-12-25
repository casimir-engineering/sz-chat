"""The Assistant with a stand-in for its service: it finds chats, asks before it reads, makes a folder, and Undo takes it back.

agent.py <published installer> <new installer> <helper> <folder>"""

import json
import pathlib

here = pathlib.Path(__file__)
source = here.with_name("translate.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("menu")')], "translate.py", "exec"))
arrive = here.with_name("arrive.py").read_text(encoding="utf-8")
calls, mood, spoken = [], {"slow": 0}, []
place = arrive[arrive.index("def stand_in"):arrive.index("calls, mood")]
old = place[place.index('            texts = json.loads'):place.index('            try:\n')]
exec(compile(place.replace(old, "            data = json.dumps(speak(asked)).encode()\n"), "arrive.py", "exec"))


def use(*tools):
    return {"choices": [{"finish_reason": "tool_calls", "message": {"role": "assistant", "content": None, "tool_calls": [
        {"id": f"c{len(spoken)}{n}", "type": "function", "function": {"name": name, "arguments": json.dumps(fields)}}
        for n, (name, fields) in enumerate(tools)]}}]}


def speak(asked):
    """What the model would say: from the last question of the person on, one step after the other."""
    talk = asked["messages"]
    since = next(n for n in range(len(talk) - 1, -1, -1) if talk[n]["role"] == "user")
    question, done = str(talk[since]["content"]), sum(m["role"] == "assistant" for m in talk[since + 1:])
    results = [str(m["content"]) for m in talk[since + 1:] if m["role"] == "tool"]
    spoken.append((question[-60:], done, results[-1][:500] if results else "", [t["function"]["name"] for t in asked.get("tools", [])]))
    if "folder" in question:
        if done == 0:
            return use(("more_tools", {"group": "folders"}), ("find_chats", {}))
        if done == 1:
            return use(("folder_create", {"name": "Harbour"}))
    elif done == 0:
        return use(("ask_access", ACCESS))
    return {"choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": "That is done." if done else "Hello."}}]}


ACCESS = {}


def rows():
    edge = screen.window().element_info.rectangle.left
    return [w.element_info.name for w in parts(control_type="Button") if w.is_visible() and 0 <= w.element_info.rectangle.left - edge < 60 and w.element_info.rectangle.width() > 200]


def ask(text, seconds=12):
    field = [w for w in parts() if w.element_info.name == "Message the assistant" and w.is_visible()][0]
    field.click_input()
    typed(text)
    keyboard.send_keys("{ENTER}")
    before = len(spoken)
    until_ = time.monotonic() + seconds
    while time.monotonic() < until_:
        if [n for n in names() if n in ("That is done.",)] or there("assistantQuestion"):
            break
        time.sleep(0.4)
    time.sleep(1)


@step("the assistant opens")
def _():
    stand_in()
    keyboard.send_keys("{ESC}")
    time.sleep(1)
    click("assistant")
    time.sleep(1.5)
    shot("assistant")
    if not there("assistantAgentName"):
        click("assistantSettings")
    find("assistantAgentName")
    click("assistantEnterKey")
    time.sleep(1)
    find("pictureKey")
    typed("not-a-real-key")
    click("saveKey")
    time.sleep(1.5)
    shot("settings")
    say("model:", [w.element_info.name for w in there("assistantModel")])
    click("assistantSettingsSave")
    time.sleep(1.5)
    shot("ready")


@step("a folder")
def _():
    ask("Please make a folder for the harbour")
    say("it says:", [n for n in names() if "That is done" in n or "Harbour" in n or "Undo" in n], "list:", rows())
    shot("folder-made")
    undo = [b for b in parts(control_type="Button") if b.is_visible() and (b.element_info.name or "").startswith("Undo")]
    say("undo:", [b.element_info.name for b in undo])
    if undo:
        undo[-1].click_input()
        time.sleep(2)
        say("after Undo:", rows())
        shot("undone")


@step("it asks before it reads")
def _():
    ask("What is new?")
    say("asks:", [w.element_info.name for w in there("assistantQuestion")], "answers:", [b.element_info.name for b in parts(control_type="Button") if (b.element_info.automation_id or "").split(".")[-1] in ("assistantNo", "assistantAll", "assistantYes", "assistantAlways")])
    shot("asks")
    if there("assistantNo"):
        click("assistantNo")
        time.sleep(3)
        shot("refused")
        say("after No:", [n for n in names() if "That is done" in n])


for line in spoken:
    say("asked of the service:", line)
say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
