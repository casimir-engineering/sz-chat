"""A photo whose way breaks off while it is being sent, in both directions: does it arrive whole, and what does the sender see meanwhile?

cut.py <published installer> <new installer> <helper> <folder>"""

import hashlib
import json
import pathlib
import sys

here = pathlib.Path(__file__)
source = here.with_name("agent.py").read_text(encoding="utf-8")
source = source[:source.index('def speak(asked)')]
exec(compile(source, str(here.with_name("agent.py")), "exec"))
from PIL import Image

local = pathlib.Path(os.environ["LOCALAPPDATA"])
kept = [p for p in local.iterdir() if p.is_dir() and any(w in p.name.lower() for w in ("sz", "shenzhen", "friends"))] + [pathlib.Path.home() / "Downloads", pathlib.Path.home() / "Pictures"]
say("folders:", [str(p) for p in kept])


def photo(name, side):
    path = pathlib.Path(work) / name
    Image.frombytes("RGB", (side, side), os.urandom(side * side * 3)).save(path, compress_level=0)
    return path


def whole(path, places):
    want = path.stat().st_size, hashlib.sha256(path.read_bytes()).hexdigest()
    found = []
    for place in places:
        for p in place.rglob("*") if place.exists() else ():
            try:
                if p.is_file() and p.stat().st_size == want[0]:
                    found.append((p.suffix, hashlib.sha256(p.read_bytes()).hexdigest() == want[1]))
            except OSError:
                pass
    return found


def helpers():
    """The helpers of SZ Chat itself, not Bo's."""
    lines = subprocess.run(["tasklist", "/FO", "CSV", "/NH", "/FI", "IMAGENAME eq szchat-helper.exe"], capture_output=True, text=True, errors="replace").stdout
    return [n for n in (line.split('","')[1] for line in lines.splitlines() if line.startswith('"')) if int(n) != bo.process.pid]


def state(view):
    item = bo.views[view]["items"][-1]
    return {k: item.get(k) for k in ("kind", "state", "status", "delivery", "progress", "label", "status_text", "meta") if item.get(k) is not None}


def listen(seconds, done=lambda: False):
    until_ = time.monotonic() + seconds
    while time.monotonic() < until_ and not done():
        try:
            bo.next(time.monotonic() + 0.2)
        except TimeoutError:
            pass
    return done()


@step("to SZ Chat, whose helper ends meanwhile")
def _():
    view = bo.ask("open_conversation", conversation_id=chat)["subscription"]
    path = photo("coming.png", 5200)
    bo.ask("send_files", conversation_id=chat, client_token=secrets.token_hex(16), files=[{"path": str(path), "display_name": path.name}])
    click(text="Accept", kind="Button", seconds=40)
    for turn in range(2):
        listen(0.4)
        say("before cut", turn + 1, state(view), "there:", whole(path, kept))
        for number in helpers():
            subprocess.run(["taskkill", "/F", "/PID", number], capture_output=True)
        listen(4)
        say("after cut", turn + 1, state(view), "helpers:", len(helpers()))
    for _ in range(5):
        listen(5)
        say("later:", state(view), "helpers:", len(helpers()), "there:", whole(path, kept))
    arrived = listen(90, lambda: bool(whole(path, kept)) and "eliver" in json.dumps(bo.views[view]["items"][-1]))
    say("arrived whole:", arrived, whole(path, kept), state(view))
    print(json.dumps(bo.views[view]["items"][-1], ensure_ascii=False)[:1500], flush=True)
    shot("coming")


def accept(seconds=30):
    """Bo takes the last photo as soon as it is offered."""
    view = bo.ask("open_conversation", conversation_id=chat)["subscription"]
    offer = lambda: [i for i in bo.views.get(view, {}).get("items", []) if any(a.get("action") == "accept_offer" for a in i.get("actions", []))]
    if listen(seconds, lambda: bool(offer())):
        for one in offer():
            bo.ask("accept_offer", transfer_id=one["transfer_id"])
        return True
    return False


@step("from SZ Chat, to someone whose app ends meanwhile")
def _():
    global bo
    path = photo("going.png", 5300)
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -LiteralPath $env:CLIP"], env=dict(os.environ, CLIP=str(path)), check=True)
    click("composer")
    keyboard.send_keys("^v")
    time.sleep(3)
    keyboard.send_keys("{ENTER}")
    places = [bo.state.parent.parent]
    say("Bo accepts:", accept())
    for turn in range(2):
        time.sleep(0.4)
        shot(f"going-{turn + 1}")
        there_ = whole(path, places)
        bo.process.kill()
        time.sleep(3)
        shot(f"cut-{turn + 1}")
        say("cut", turn + 1, "there:", there_, "SZ Chat says:", [n for n in names() if any(w in n.lower() for w in ("deliver", "sending", "going.png", "waiting"))][-4:])
        bo = Peer(helper, work, "bo")
        say("Bo is back, has to accept again:", accept(2))
    view = bo.ask("open_conversation", conversation_id=chat)["subscription"]
    arrived = listen(120, lambda: bool(whole(path, places)))
    time.sleep(5)
    say("arrived whole:", arrived, whole(path, places), "SZ Chat says:", [n for n in names() if any(w in n.lower() for w in ("deliver", "sending", "going.png", "waiting"))][-4:])
    shot("gone")


def told():
    """What stands below the last messages in SZ Chat."""
    return [n for n in names() if any(w in n.lower() for w in ("deliver", "sending", "waiting", "sent", "seen"))][-3:]


@step("small photos, just as the other one's app ends")
def _():
    global bo
    places = [bo.state.parent.parent]
    for turn, away in enumerate((0.3, 0.8, 6), 1):
        path = photo(f"small-{'x' * turn}.png", 260 + turn)
        subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -LiteralPath $env:CLIP"], env=dict(os.environ, CLIP=str(path)), check=True)
        click("composer")
        keyboard.send_keys("^v")
        time.sleep(2)
        bo.process.kill()
        keyboard.send_keys("{ENTER}")
        time.sleep(away)
        say("away for", away, "there:", whole(path, places), "SZ Chat says:", told())
        shot(f"small-{turn}-away")
        bo = Peer(helper, work, "bo")
        say("Bo accepts:", accept(15))
        for _ in range(8):
            listen(2)
            say("  there:", whole(path, places), "SZ Chat says:", told())
            if whole(path, places):
                break
        listen(3)
        shot(f"small-{turn}")
        say("away for", away, "in the end there:", whole(path, places), "SZ Chat says:", told())


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
