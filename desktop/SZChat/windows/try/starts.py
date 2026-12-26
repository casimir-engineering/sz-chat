"""Many starts, each with a new message waiting: are the bar over the chat and the button in the field there every time?

starts.py <new installer> <helper> <folder> [how often]"""

import os
import pathlib
import subprocess
import sys

times = int(sys.argv[4]) if len(sys.argv) > 4 else 12
sys.argv = [sys.argv[0], sys.argv[1], *sys.argv[1:4]]
source = pathlib.Path(__file__).with_name("translate.py").read_text(encoding="utf-8")
exec(compile(source[source.index("import os"):source.index('@step("menu")')], "translate.py", "exec"))


def wait(name, seconds):
    began_ = time.monotonic()
    while time.monotonic() - began_ < seconds:
        if found := there(name):
            return round(time.monotonic() - began_, 1), found[0].element_info.name
        time.sleep(0.1)
    return None


write("你好，我们明天见。")
time.sleep(4)
say("before the starts, bar:", wait("translateTurn", 10))
bad = 0
for number in range(1, times + 1):
    leave()
    write(f"第{number}次：明天下午三点我们在仓库门口见面。")
    time.sleep(1)
    launched = time.monotonic()
    subprocess.Popen([str(home / "SZ Chat.exe")], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    screen.window(60)
    screen.chat("Bo Lindgren")
    opened = round(time.monotonic() - launched, 1)
    bar = wait("translateTurn", 12)
    click("composer")
    keyboard.send_keys("^a{DELETE}")
    typed("Good morning to you")
    button = wait("translateWriting", 12)
    came = any(f"第{number}次" in n for n in names())
    if not bar or not button:
        bad += 1
        shot(f"missing-{number}")
        time.sleep(20)
        say("start", number, "20 s later: bar", bool(there("translateTurn")), "button", bool(there("translateWriting")))
    say("start", number, "chat open after", opened, "s; bar:", bar, "button:", button, "new message there:", came)
    click("composer")
    keyboard.send_keys("^a{DELETE}")
shot("last")
say("starts with something missing:", bad, "of", times)
os._exit(0)
