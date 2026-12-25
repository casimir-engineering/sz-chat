"""How often the field in a notification takes what is typed, one notification after the other.

field.py <published installer> <new installer> <helper> <folder> ours|another"""

import pathlib
import sys

here = pathlib.Path(__file__)
which = sys.argv.pop()
source = here.with_name("agent.py").read_text(encoding="utf-8")
source = source[:source.index('def speak(asked)')]
exec(compile(source, str(here.with_name("agent.py")), "exec"))
from _ctypes import COMError
from toast import another, answer, home, press

screen.window().close()
time.sleep(9)
if which == "another":
    leave()
took = []
for turn in range(1, 41):
    text = f"Tea or coffee {turn}?"
    if which == "ours":
        bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text=text)
    else:
        another(text)
    try:
        toast, at = answer(which, text, "Tea")
        press(toast, "Send" if at else "Move this notification")
    except (COMError, TimeoutError, StopIteration) as error:
        at = type(error).__name__
    took.append(at)
    if which == "ours" and turn % 4 == 0:  # and with the window opened in between, as a person does
        subprocess.Popen([str(home / "SZ Chat.exe")])
        screen.window(30)
        time.sleep(2)
        screen.window().close()
        time.sleep(3)
    say(which, turn, "typed at click", at)
    time.sleep(3)
say(which, "all:", took)
os._exit(0)
