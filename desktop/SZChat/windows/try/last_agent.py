"""The agent used last is there again after a restart, and the assistant opened from a chat may read that chat once.

last_agent.py <new installer> <helper> <folder>"""

import pathlib
import sys

sys.argv.insert(1, sys.argv[1])
source = pathlib.Path(__file__).with_name("agent.py").read_text(encoding="utf-8")
exec(compile(source[source.index("import json"):source.index('@step("a folder")')], "agent.py", "exec"))


def chosen():
    return [w.element_info.name or w.window_text() for w in there("assistantAgentChooser")] + [
        w.iface_value.CurrentValue for w in there("assistantAgentChooser") if hasattr(w, "iface_value") and w.iface_value]


def choose(name):
    click("assistantAgentChooser")
    time.sleep(1)
    shot("choose")
    lines = [w for w in parts() if (w.element_info.name or "") == name and w.element_info.control_type in ("ListItem", "MenuItem", "Button", "Text") and w.is_visible()]
    lines[-1].click_input()
    time.sleep(2)


def rename(name):
    find("assistantAgentName").click_input()
    keyboard.send_keys("^a")
    typed(name)
    click("assistantSettingsSave")
    time.sleep(2)


def again():
    leave()
    start()
    click("assistant")
    time.sleep(2)
    return chosen()


@step("two agents")
def _():
    click("assistantSettings")
    rename("Alpha")
    say("now:", chosen())
    choose("New assistant…")
    rename("Beta")
    say("a new one:", chosen())
    say("after a restart, Beta expected:", again())
    shot("beta")


@step("the first one again")
def _():
    choose("Alpha")
    say("chosen:", chosen())
    say("after a restart, Alpha expected:", again())
    shot("alpha")
    choose("Beta")
    told = [w for w in parts() if w.element_info.name == "Message the assistant" and w.is_visible()][0]
    told.click_input()
    typed("Hello")
    keyboard.send_keys("{ENTER}")
    time.sleep(5)
    say("after a question and a restart, Beta expected:", again())


@step("from a chat")
def _():
    screen.chat("Bo Lindgren")
    time.sleep(1)
    shot("chat")
    say("button:", [w.element_info.name for w in there("assistantHere")])
    click("assistantHere")
    time.sleep(2)
    shot("from-chat")
    say("it says:", [w.element_info.name for w in there("assistantContextSummary")], "agent:", chosen())


bo.stop()
say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
