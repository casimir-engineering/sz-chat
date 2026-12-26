"""How soon one's own words are translated in a chat of a linked app: the first time after a start, with a few seconds of writing before.

near.py <new installer> <helper> <folder>"""

import os
import pathlib

source = pathlib.Path(__file__).with_name("apps.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("the menu of the tab")')], "apps.py", "exec"))
source = pathlib.Path(__file__).with_name("writing.py").read_text(encoding="utf-8")
exec(compile(source[source.index("WORDS ="):source.index('@step("the button and the question")')], "writing.py", "exec"))
import subprocess

from pywinauto import keyboard
from screen import typed

home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat"

source = pathlib.Path(__file__).with_name("translate.py").read_text(encoding="utf-8")
exec(compile(source[source.index("def start():"):source.index("def step(what)")], "translate.py", "exec"))


def soon(words):
    fill(words)
    time.sleep(5)
    click("translateWriting")
    return wait(lambda: field() != words)


@step("agree")
def _():
    tell("我们明天在码头见面，好吗？")
    screen.chat("Weekend")
    time.sleep(2)
    fill(WORDS)
    click("translateWriting")
    answer()
    say("first of all:", wait(lambda: field() != WORDS), field())


@step("after a start")
def _():
    for turn in range(3):
        leave()
        start()
        screen.press(text="Example Chat", kind="TabItem")
        screen.chat("Weekend")
        say("after start", turn + 1, "seconds:", soon(f"The ferry leaves at {turn + 7} from the old pier."), field())


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
