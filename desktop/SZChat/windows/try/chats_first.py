"""What the Assistant is told it may read, and what changed since its last answer. The model is a stand-in on this machine.

chats_first.py <new installer> <helper> <folder>"""

import pathlib
import sys

sys.argv.insert(1, sys.argv[1])
source = pathlib.Path(__file__).with_name("agent.py").read_text(encoding="utf-8")
exec(compile(source[source.index("import json"):source.index('@step("a folder")')], "agent.py", "exec"))

systems = []


def speak(asked):
    talk = asked["messages"]
    systems.append(str(talk[0]["content"]))
    since = next(n for n in range(len(talk) - 1, -1, -1) if talk[n]["role"] == "user")
    question, done = str(talk[since]["content"]), sum(m["role"] == "assistant" for m in talk[since + 1:])
    spoken.append(question[-40:])
    if "folder" in question and done == 0:
        return use(("find_chats", {}))
    if "folder" in question and done == 1:
        return use(("folder_create", {"name": "Harbour", "chats": ["c1"]}))
    return {"choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": f"Answer {len(spoken)}."}}]}


def told(question):
    """Asks, and gives back what the app said about the access."""
    before = len(systems)
    field = [w for w in parts() if w.element_info.name == "Message the assistant" and w.is_visible()][0]
    field.click_input()
    typed(question)
    keyboard.send_keys("{ENTER}")
    limit = time.monotonic() + 20
    while time.monotonic() < limit and not [n for n in names() if n == f"Answer {len(spoken)}." and len(systems) > before]:
        time.sleep(0.4)
    time.sleep(1)
    last = systems[-1] if len(systems) > before else "NOTHING ASKED"
    return last[last.index("language is"):] if "language is" in last else last[-400:]


def access(tick):
    """Until I turn it off: the folder on or off."""
    way = there("assistantChangeAccess") or there("assistantContext") or there("assistantChangeContext")
    say("way in:", [w.element_info.name for w in way])
    way[0].click_input()
    time.sleep(1.5)
    click("assistantLasting")
    time.sleep(0.6)
    row = [w for w in parts() if w.is_visible() and (w.element_info.name or "").startswith("Harbour") and w.element_info.control_type in ("ListItem", "CheckBox")][-1]
    box = row.element_info.rectangle
    screen.mouse.click("left", (box.left + 12, (box.top + box.bottom) // 2))
    time.sleep(0.6)
    shot("access-" + tick)
    click("assistantAccessSave")
    time.sleep(2)


@step("the instructions")
def _():
    say("without access:", told("Hello"))
    say("chats first in the instructions:", "look in the chats first" in systems[-1])
    say("folder:", told("Please make a folder"))


@step("a folder is opened for good")
def _():
    access("on")
    say("since then:", told("What is new"))
    say("once more:", told("And now"))
    shot("asked")


@step("after a restart")
def _():
    leave()
    start()
    click("assistant")
    time.sleep(1.5)
    say("key asked again:", bool(there("pictureKey")))
    say("after the restart:", told("Still there"))
    shot("restarted")


@step("taken back")
def _():
    access("off")
    say("taken back:", told("And today"))
    shot("taken-back")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
