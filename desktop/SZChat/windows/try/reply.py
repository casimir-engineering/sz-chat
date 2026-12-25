"""Whether what is sent from a notification arrives: with SZ Chat in the tray, and after its process ended. And "Mark as read".

reply.py <published installer> <new installer> <helper> <folder>"""

import pathlib
import sys

here = pathlib.Path(__file__)
source = here.with_name("agent.py").read_text(encoding="utf-8")
source = source[:source.index('def speak(asked)')]
exec(compile(source, str(here.with_name("agent.py")), "exec"))
from toast import answer, home, press

view = bo.ask("open_conversation", conversation_id=chat)["subscription"]


def running():
    lines = subprocess.run(["tasklist", "/FO", "CSV", "/NH", "/FI", "IMAGENAME eq SZ Chat.exe"], capture_output=True, text=True, errors="replace").stdout
    return [line.split('","')[1] for line in lines.splitlines() if line.startswith('"')]


def turn(text, word, ended=False):
    bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text=text)
    toast, at = answer("ours", text, word)
    if ended:
        for number in running():
            subprocess.run(["taskkill", "/F", "/PID", number], capture_output=True)
        time.sleep(2)
        say("ended:", running())
    press(toast, "Send")
    began_at = time.monotonic()
    try:
        bo.wait(view, lambda d: word in json.dumps(d["items"]), 60)
        say(word, "typed at click", at, "arrived after", round(time.monotonic() - began_at, 1), "s; running:", len(running()))
    except TimeoutError:
        say(word, "typed at click", at, "DID NOT ARRIVE; running:", len(running()))
        from pywinauto import Desktop
        from toast import front
        say("in front:", front())
        for top in Desktop(backend="uia").windows():
            if top.element_info.name.startswith("SZ Chat") or any(str(top.element_info.process_id) == n for n in running()):
                say("window:", top.element_info.name, [w.element_info.name for w in top.descendants(control_type="Text") if word in (w.element_info.name or "")
                    or "reply" in (w.element_info.name or "")], [w.window_text() for w in top.descendants(control_type="Edit")][:4])
        shot("ended-behind")
        if screen.windows():
            screen.window().set_focus()
            time.sleep(1)
            shot("ended-window")
    shot(word)
    time.sleep(4)


screen.window().close()
time.sleep(9)
turn("Tea or coffee 1?", "Teaone")
turn("Tea or coffee 2?", "Teatwo")
bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="Nothing to answer")
press(screen.toast("Nothing to answer"), "Mark as read")
time.sleep(3)
shot("marked")
subprocess.Popen([str(home / "SZ Chat.exe")])
screen.window(30)
time.sleep(3)
say("rows:", [w.element_info.name for w in screen.parts() if "Bo Lindgren" in (w.element_info.name or "")])
shot("after-mark")
screen.window().close()
time.sleep(6)
turn("Tea or coffee 3?", "Teathree", ended=True)
say("done")
os._exit(0)
