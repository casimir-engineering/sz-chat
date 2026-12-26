"""A large file that is on this computer already, sent and accepted once more: how long until it is whole, and whether the app
answers meanwhile.

twice.py <new installer> <helper> <folder>"""

import hashlib
import json
import pathlib
import sys

sys.argv.insert(1, sys.argv[1])
source = pathlib.Path(__file__).with_name("translate.py").read_text(encoding="utf-8")
exec(compile(source[source.index("import os"):source.index('@step("menu")')], "translate.py", "exec"))

SIZE = 300 * 1024 * 1024
real = work / "Harbour.bin"
real.write_bytes(os.urandom(SIZE))
view = bo.ask("open_conversation", conversation_id=chat)["subscription"]
wanted = hashlib.sha256(real.read_bytes()).hexdigest()


def sent():
    return [i for i in bo.views.get(view, {}).get("items", []) if "Harbour" in json.dumps(i)]


def again(name):
    bo.ask("send_files", conversation_id=chat, client_token=secrets.token_hex(16), files=[{"path": str(real), "display_name": name}])
    find(text="Accept", kind="Button", seconds=60)
    time.sleep(2)
    offer = [w for w in parts(control_type="Button") if w.is_visible() and (w.element_info.name or "").startswith("Accept")][-1]
    offer.click_input()
    time.sleep(1.5)
    shot("asked-" + name[:5])
    known = {w.window_text() for w in screen.windows()}
    sure = [b for w in screen.windows() for b in w.descendants(control_type="Button") if b.is_visible() and "Accept" in (b.element_info.name or "") and b.element_info.rectangle != offer.element_info.rectangle]
    say("windows:", known, "asks:", [b.element_info.name for b in sure])
    if sure:
        sure[-1].click_input()
    begin = time.monotonic()
    # The library is asked for something small the whole time: what the person writes has to go out meanwhile.
    click("composer")
    typed(f"Meanwhile {name[:7]}")
    keyboard.send_keys("{ENTER}")
    bo.wait(view, lambda d: f"Meanwhile {name[:7]}" in json.dumps(d), 60)
    written = round(time.monotonic() - begin, 1)
    limit = time.monotonic() + 180
    whole = None
    while time.monotonic() < limit and whole is None:
        for place in (pathlib.Path(os.environ["USERPROFILE"]), pathlib.Path(os.environ["LOCALAPPDATA"])):
            for file in place.rglob(name.rsplit(".", 1)[0] + "*"):
                try:
                    if file.is_file() and file != real and file.stat().st_size == SIZE:
                        whole = file
                except OSError:
                    pass
        time.sleep(0.3)
    took = round(time.monotonic() - begin, 1)
    time.sleep(2)
    say(name, "my message reached Bo after", written, "s; whole after", took, "s:", whole and hashlib.sha256(whole.read_bytes()).hexdigest() == wanted)
    say("shown:", [n for n in names() if name[:7] in n or "MB" in n][-4:])
    shot(name[:7])


@step("the first time")
def _():
    again("First file.bin")


@step("the same file again")
def _():
    again("Again the file.bin")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
bo.stop()
os._exit(0)
