"""Both libraries' logs of calls at the start and of a start without a call, with the times of what the script did.

ringlog.py <published installer> <new installer> <helper> <folder>"""

import pathlib

source = pathlib.Path(__file__).with_name("ring.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('state()\ntime.sleep(4)\nfor number')], "ring.py", "exec"))
import shutil

out = pathlib.Path("shots")
out.mkdir(exist_ok=True)
notes = open(out / "times.txt", "a", encoding="utf-8")


def mark(*words):
    line = f"{time.time():.2f} " + " ".join(map(str, words))
    print("RESULT", line, flush=True)
    notes.write(line + "\n")
    notes.flush()


def watch_list(until_, call=None, stop=lambda: False):
    """Every change of Bo's list and of his call, with the time."""
    seen_, asked = None, None
    while time.time() < until_ and not stop():
        now = presence(0.03)
        if now != seen_:
            seen_ = now
            mark("Bo's list:", now)
        if call:
            told = state(call)
            told = {k: v for k, v in told.items() if k in ("state", "connecting", "route", "reason")}
            if told != asked:
                asked = told
                mark("Bo's call:", told)
            if told["state"] == "idle":
                return


def running():
    names_ = subprocess.run(["tasklist", "/fo", "csv", "/nh"], capture_output=True, text=True).stdout
    return "SZ Chat.exe" in names_, names_.count("szchat-helper.exe")


state()
time.sleep(4)
# The library that keeps a log, in place of the released one, which keeps none.
subprocess.run([str(home / "SZ Chat.exe"), "--quit"], timeout=30)
time.sleep(4)
if not os.environ.get("KEEP"):
    shutil.copy(helper, home / "szchat-helper.exe")
launch()
screen.window(60)
time.sleep(10)
for turn, calls_ in (("start without a call", False), ("start and the chat opened", False), ("call at the start 1", True), ("call at the start 2", True), ("call at the start 3", True)):
    @step(turn)
    def _():
        mark("==", turn)
        mark("app is told to quit")
        subprocess.run([str(home / "SZ Chat.exe"), "--quit"], timeout=30)
        watch_list(time.time() + 7)
        mark("app running, helpers running (one is Bo's):", running())
        launch()
        mark("app started")
        call = None
        if calls_:
            call = bo.ask("call_start", conversation_id=chat)["call_id"]
            mark("Bo calls")
        rang = []
        if "opened" in turn:
            screen.window(60)
            screen.chat("Bo Lindgren")
            mark("chat with Bo opened in the app")

        def answer():
            if call and screen.windows() and button("Answer"):
                rang.append(1)
                return True
            return not call and (presence(0) or "").startswith("Online")
        watch_list(time.time() + 40, call, answer)
        mark("RINGS" if rang else "no ringing" if call else "connected" if (presence(0) or "").startswith("Online") else "not connected")
        shot(turn.replace(" ", "-"))
        if call:
            over(call)
            mark("call ended")


for place_ in pathlib.Path(os.environ["LOCALAPPDATA"]).glob("SZChat/**/helper.log*"):
    shutil.copy(place_, out / ("called-" + place_.name + ".txt"))
for place_ in bo.state.glob("helper.log*"):
    shutil.copy(place_, out / ("caller-" + place_.name + ".txt"))
say("logs:", [(f.name, f.stat().st_size) for f in out.glob("*.txt")])
say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
