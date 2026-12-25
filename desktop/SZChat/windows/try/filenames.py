"""Received files and their names, before and after an update.

filenames.py <old installer> <new installer, or -> <the old one's helper> <folder>"""

import pathlib
import sys

fixed = None if sys.argv[2] == "-" else pathlib.Path(sys.argv[2]).resolve()
sys.argv[2] = sys.argv[1]
source = pathlib.Path(__file__).with_name("translate.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("menu")')], "translate.py", "exec"))

downloads = pathlib.Path.home() / "Downloads"
sent = {}


def rows():
    edge = screen.window().element_info.rectangle.left
    found = {}
    for w in parts(control_type="Button"):
        name, box = w.element_info.name or "", w.element_info.rectangle
        if w.is_visible() and 0 <= box.left - edge < 60 and box.width() > 200:
            found[box.top] = name
    return [found[top] for top in sorted(found)]


def give(name, size=70_000):
    """Bo sends a file of that name, as a Mac or a phone can have it."""
    real = work / f"f{len(sent)}.bin"
    real.write_bytes(secrets.token_bytes(size))
    sent[name] = real.read_bytes()
    bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text="", attachments=[{"path": str(real), "display_name": name}])


def take(seconds=20):
    """Accepts what waits for it."""
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        ask = [b for b in parts(control_type="Button") if b.is_visible() and b.element_info.name == "Accept"]
        if ask:
            before = len(parts(control_type="Button"))
            ask[-1].click_input()
            time.sleep(0.8)
            if len(parts(control_type="Button")) > before:
                click(text="Accept", kind="Button")
            time.sleep(3)
            return True
        time.sleep(0.5)
    return False


def files():
    """What lies in Downloads, and which of the sent ones it is."""
    return {f.name: next((n for n, b in sent.items() if b == f.read_bytes()), "?") for f in downloads.iterdir() if f.is_file() and f.suffix != ".ini"}


def seen():
    return [n for n in names() if any(k in n for k in ("Saved to", "Receiv", "Finishing", "arrive", "Waiting for", "Starting", "Couldn", "Setting", "Try again"))]


def version():
    import win32api
    info = win32api.GetFileVersionInfo(str(home / "SZ Chat.exe"), "\\")
    return info["FileVersionLS"] >> 16, info["FileVersionLS"] & 65535


@step("before the repair")
def _():
    say("version:", version(), "chats:", rows())
    write("A message from before")
    time.sleep(2)
    give("plan.pdf")
    say("accepted:", take())
    say("an ordinary name:", files(), seen())
    give("Who comes?.pdf")
    say("accepted:", take())
    time.sleep(5)
    say("Who comes?.pdf:", files(), seen())
    shot("arrived")
    leave()
    start()
    time.sleep(12)
    say("after a restart, chats:", rows(), seen())
    shot("restarted")


@step("the update over it")
def _():
    if not fixed:
        return
    print("installed", subprocess.run([str(fixed), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode, flush=True)
    time.sleep(3)
    start()
    time.sleep(10)
    say("version:", version(), "chats:", rows())
    screen.chat("Bo Lindgren")
    time.sleep(3)
    say("the message is there:", any("A message from before" in n for n in names()), "files:", files(), seen())
    shot("repaired")


@step("new files with such names")
def _():
    if not fixed:
        return
    for name in ("Who comes?.pdf", "a:b.txt", "CON.txt", "nul", 'a "b" <c> |d*.txt', "ends with dots...", "COM1.tar.gz"):
        give(name)
        took = take()
        time.sleep(2)
        say(repr(name), "accepted:", took, "is now:", [n for n, of in files().items() if of == name], seen()[-1:])
    shot("new-names")
    leave()
    start()
    time.sleep(6)
    say("after a restart, chats:", rows())
    screen.chat("Bo Lindgren")
    write("And on we go")
    time.sleep(3)
    say("new messages come in:", any("And on we go" in n for n in names()))
    shot("after")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
