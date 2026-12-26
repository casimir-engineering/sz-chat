"""A friend's chat before anybody was chosen to translate: what is asked, and that it is translated then.

first74.py <new installer> <helper> <folder>"""

import pathlib

source = pathlib.Path(__file__).with_name("translate.py").read_text(encoding="utf-8")
start_, end_ = source.index("import os"), source.index('@step("menu")')
import sys
sys.argv.insert(1, sys.argv[1])
exec(compile(source[start_:end_], "translate.py", "exec"))


@step("the first click")
def _():
    # From 76 on, only messages with Chinese characters are offered.
    write("明天下午三点我们在仓库门口见面。")
    bubble("明天")
    time.sleep(2)
    say("bar:", [n for n in names() if n.startswith("Translate to")])
    click("translateTurn")
    time.sleep(2)
    shot("asked")
    say("on the screen:", [n for n in names() if "server" in n or "ranslat" in n])
    yes = [b for b in parts(control_type="Button") if b.element_info.name in ("Translate", "Turn on", "OK") and b.is_visible()]
    if yes:
        yes[-1].click_input()
    say("translated:", until(["three", "3 p", "3:00", "warehouse"], 40))
    shot("then")


bo.stop()
say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
