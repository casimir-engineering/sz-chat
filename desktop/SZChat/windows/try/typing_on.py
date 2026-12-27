"""Typing on after sending, a reply being typed while its notification changes, and the window's size and place.

typing_on.py <installer> <helper> <folder>"""

import ctypes
import pathlib
import time

import screen

here = pathlib.Path(__file__)
source = here.with_name("toast.py").read_text(encoding="utf-8")
exec(compile(source[:source.index("    for turn in range(1, 7):")].replace("def main():", "def main():\n    global bo, chat, view"), "toast.py", "exec"))
main()
began, bad = time.monotonic(), []


def say(good, *what):
    if not good:
        bad.append(what[0])
    print(f"RESULT [{time.monotonic() - began:5.1f}]", "right:" if good else "WRONG:", *what, flush=True)


def got(words, seconds=20):
    try:
        bo.wait(view, lambda d: any(i.get("text") == words for i in d["items"]), seconds)
        return True
    except TimeoutError:
        return False


def written():
    return (find("composer").window_text() or "").strip()


screen.chat("Bo Lindgren")
click("composer")
keyboard.send_keys("First{ENTER}second words", with_spaces=True, pause=0.01)
time.sleep(2)
say(got("First") and written() == "second words", "typed on after sending:", repr(written()))
keyboard.send_keys("{ENTER}")
say(got("second words"), "the next message arrived whole")
shot("typed")

window = screen.window()
ctypes.windll.user32.MoveWindow(ctypes.c_void_p(window.element_info.handle), 120, 60, 900, 640, True)
time.sleep(1)
before = screen.window().element_info.rectangle
window.close()
time.sleep(8)
for words in ("Tea or coffee?", "And cake?"):
    bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text=words)
try:
    alert = screen.toast("Tea or coffee?")
    field = alert.descendants(control_type="Edit")[0]
    field.click_input()
    time.sleep(1)
    screen.typed("Tea")
    time.sleep(1)
    kind = ctypes.create_unicode_buffer(200)
    ctypes.windll.user32.GetClassNameW(ctypes.c_void_p(ctypes.windll.user32.GetForegroundWindow()), kind, 200)
    print("RESULT in front while typing:", kind.value, flush=True)
    if "Tea" not in (field.get_value() or ""):
        print("RESULT the field took nothing: nothing seen about the change", flush=True)
    else:
        items = bo.wait(view, lambda d: any(i.get("text") == "And cake?" for i in d["items"]))["items"]
        bo.ask("recall_message", conversation_id=chat, item_id=[i for i in items if i.get("text") == "And cake?"][0]["item_id"])
        time.sleep(5)
        shot("changed")
        say("Tea" in (field.get_value() or ""), "the reply is still there after the change:", repr(field.get_value()))
        press(alert, "Send")
        say(got("Tea"), "the reply arrived")
except Exception as error:
    shot("toast")
    print("RESULT notification:", type(error).__name__, error, screen.notices(), flush=True)
subprocess.run([str(home / "SZ Chat.exe"), "--quit"])
time.sleep(3)
subprocess.Popen([str(home / "SZ Chat.exe")])
after = screen.window(40).element_info.rectangle
time.sleep(1)
say(str(before) == str(after), "size and place after a new start:", before, after)
shot("again")
print("RESULT bad:", bad, flush=True)
bo.stop()
os._exit(bool(bad))
