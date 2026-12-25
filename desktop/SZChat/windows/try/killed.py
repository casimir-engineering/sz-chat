"""The app and its library are ended hard and started again: does a message written at that moment arrive, both ways? Then calls at the start.

killed.py <published installer> <new installer> <Bo's helper: the new one or the released one> <folder>"""

import json
import pathlib

source = pathlib.Path(__file__).with_name("start65.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('short = os.environ')], "start65.py", "exec"))
view = bo.ask("open_conversation", conversation_id=chat)["subscription"]


def item(text):
    try:
        bo.next(time.monotonic() + 0.1)
    except TimeoutError:
        pass
    found = [i for i in bo.views.get(view, {}).get("items", []) if text in json.dumps(i, ensure_ascii=False)]
    return str(found[-1].get("status") or found[-1].get("delivery") or "there") if found else None


def helpers():
    told = subprocess.run(["tasklist", "/fi", "imagename eq szchat-helper.exe", "/fo", "csv", "/nh"], capture_output=True, text=True).stdout
    return [int(line.split('","')[1]) for line in told.splitlines() if line.startswith('"')]


def shown(text):
    return bool(screen.windows()) and any(text in (p.element_info.name or "") for p in parts() if p.is_visible())


for number in range(1, 4):
    @step("ended hard")
    def _():
        until_ = time.time() + 40
        while time.time() < until_ and not (presence() or "").startswith("Online"):
            pass
        mark("== ended hard", number, "; Bo's list before:", presence())
        subprocess.run(["taskkill", "/f", "/im", "SZ Chat.exe"], capture_output=True)
        for pid in helpers():
            if pid != bo.process.pid:
                subprocess.run(["taskkill", "/f", "/pid", str(pid)], capture_output=True)
        mark("left running:", running(), "; Bo's list:", presence())
        started, text = launch(), f"Are you back {number}"
        bo.ask("send_message", conversation_id=chat, client_token=secrets.token_hex(16), text=text)
        mark("app started, Bo wrote")
        last, there_ = None, None
        while time.monotonic() - started < 60:
            now = item(text)
            if now != last:
                last = now
                mark(round(time.monotonic() - started, 1), "s: at Bo's it says", now)
            if there_ is None and shown(text):
                there_ = round(time.monotonic() - started, 1)
                mark("in the app after", there_, "s")
            if there_ is not None and time.monotonic() - started > there_ + 6:
                break
        results.setdefault("message after a hard end, in the app after", []).append(there_)
        shot(f"hard-{number}")

for number in range(1, 3):
    @step("call in the second of the start")
    def _():
        mark("== call in the second of the start", number)
        ring("call in the second of the start", 0)

for name, values in results.items():
    say(name + ":", values)
say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
