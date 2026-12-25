"""Library 65: how soon the app is connected after a start, and calls at the start, from before it, and the moment it is there.

start65.py <published installer> <new installer> <the library that keeps a log> <folder>"""

import pathlib

source = pathlib.Path(__file__).with_name("ringlog.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('for turn, calls_ in')], "ringlog.py", "exec"))

results = {}


def quit_and_wait(seconds=7):
    mark("app is told to quit")
    subprocess.run([str(home / "SZ Chat.exe"), "--quit"], timeout=30)
    watch_list(time.time() + seconds)


def ring(turn, before):
    """before: seconds from the call to the start; None: the call comes the moment Bo's list says Online."""
    quit_and_wait()
    call = None
    if before:
        call = bo.ask("call_start", conversation_id=chat)["call_id"]
        mark("Bo calls")
        watch_list(time.time() + before, call)
    started = launch()
    mark("app started")
    if before is None:
        watch_list(time.time() + 40, None, lambda: (presence(0) or "").startswith("Online"))
        mark("connected after", round(time.monotonic() - started, 1), "s")
    if call is None:
        call = bo.ask("call_start", conversation_id=chat)["call_id"]
        mark("Bo calls")
    called, rang = time.monotonic(), []

    def answer():
        if screen.windows() and button("Answer"):
            rang.append(round(time.monotonic() - (started if before is not None else called), 1))
            return True
    watch_list(time.time() + 32, call, answer)
    mark("RINGS" if rang else "no ringing", rang)
    results.setdefault(turn, []).append(rang[0] if rang else None)
    shot(turn.replace(" ", "-"))
    if rang:
        button("Answer")[-1].click_input()
        story = answers(call)
        time.sleep(2)
        mark("answered:", story, "after 2 s:", state(call)["state"])
    over(call)


short = os.environ.get("SHORT")
for number in range(1 if short else 4):
    @step("start alone")
    def _():
        mark("== start alone", number + 1)
        quit_and_wait()
        started = launch()
        mark("app started")
        watch_list(time.time() + 40, None, lambda: (presence(0) or "").startswith("Online"))
        there_ = (presence(0) or "").startswith("Online")
        results.setdefault("connected after a start alone", []).append(round(time.monotonic() - started, 1) if there_ else None)
        mark("connected:", there_, results)
        time.sleep(3)
for turn, before, times_ in (("call in the second of the start", 0, 2 if short else 5), ("call waiting for 5 s", 5, 1 if short else 4), ("call the moment it is connected", None, 1 if short else 4)):
    for number in range(times_):
        @step(turn)
        def _():
            mark("==", turn, number + 1)
            ring(turn, before)

for name, values in results.items():
    say(name + ":", values)
for place_ in pathlib.Path(os.environ["LOCALAPPDATA"]).glob("SZChat/**/helper.log*"):
    shutil.copy(place_, out / ("called-" + place_.name + ".txt"))
for place_ in bo.state.glob("helper.log*"):
    shutil.copy(place_, out / ("caller-" + place_.name + ".txt"))
say("logs:", [(f.name, f.stat().st_size) for f in out.glob("*.txt")])
say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
