"""Calls right after a start, in both directions: does it ring, and is there a call once it is answered?

ring.py <published installer> <new installer> <helper> <folder> [how often]"""

import pathlib
import sys

times = int(sys.argv[5]) if len(sys.argv) > 5 else 3
source = pathlib.Path(__file__).with_name("translate.py").read_text(encoding="utf-8")
exec(compile(source[:source.index('@step("menu")')], "translate.py", "exec"))


def button(name):
    return [b for b in parts(control_type="Button") if b.is_visible() and b.element_info.name == name]


def state(call=None):
    now = bo.ask("call_poll", **({"call_id": call} if call else {}))
    return now


def launch():
    subprocess.Popen([str(home / "SZ Chat.exe")], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return time.monotonic()


def answers(call, seconds=15):
    began, story = time.monotonic(), []
    while time.monotonic() - began < seconds:
        now = state(call)["state"]
        if not story or story[-1][1] != now:
            story.append((round(time.monotonic() - began, 1), now))
        if now in ("active", "idle"):
            break
        time.sleep(0.05)
    return story


def over(call):
    try:
        bo.ask("call_end", call_id=call)
    except AssertionError:
        pass
    time.sleep(3)


listed = bo.sub("list")


def presence(wait=0.05):
    """What Bo's list says about the app's side now."""
    try:
        bo.next(time.monotonic() + wait)
    except TimeoutError:
        pass
    row = [r for r in bo.views.get(listed, {}).get("rows", []) if r.get("conversation_id") == chat]
    route = (row[0].get("route") if row else "no row") or "not connected"
    return route if isinstance(route, str) else next((str(v) for k, v in route.items() if "label" in k and v), str(route))[:80]


def follow(wanted, seconds):
    """Every change until it says so, or not any more."""
    began, told = time.monotonic(), []
    while time.monotonic() - began < seconds:
        now = presence()
        if not told or told[-1][1] != now:
            told.append((round(time.monotonic() - began, 1), now))
        if wanted(now or ""):
            return True, told
    return False, told


state()
time.sleep(4)
for number in range(times):
    @step(f"Bo calls the moment the connection is there, {number + 1}")
    def _():
        leave()
        say("after quitting, Bo's list:", follow(lambda t: not t.startswith(("Online", "On ")), 45)[1])
        launched = launch()
        there_, told = follow(lambda t: t.startswith("Online"), 60)
        say("after the start, Bo's list:", told)
        if not there_:
            return
        call = bo.ask("call_start", conversation_id=chat)["call_id"]
        called, rang = time.monotonic(), None
        while time.monotonic() - called < 32 and state(call)["state"] != "idle":
            if screen.windows() and (yes := button("Answer")):
                rang = round(time.monotonic() - called, 1)
                break
            time.sleep(0.1)
        say("called", round(called - launched, 1), "s after the start; rings after:", rang)
        shot(f"moment-{number + 1}")
        if rang is not None:
            yes[-1].click_input()
            say("answered:", answers(call))
            time.sleep(2)
            say("still there after 2 s:", state(call)["state"])
        over(call)


for number in range(1):
    @step(f"Bo calls right after a start, {number + 1}")
    def _():
        leave()
        time.sleep(3)
        launched, call, refused = launch(), None, set()
        story, rang = [], None
        while time.monotonic() - launched < 45:
            if call is None:
                try:
                    call = bo.ask("call_start", conversation_id=chat)["call_id"]
                    say("Bo calls", round(time.monotonic() - launched, 2), "s after the start; before that:", sorted(refused))
                except AssertionError as error:
                    refused.add(str(error)[:160])
                    time.sleep(0.1)
                    continue
            now = state(call)
            now["reason"] = presence(0.01)
            if not story or story[-1][1:] != (now["state"], now["reason"]):
                story.append((round(time.monotonic() - launched, 1), now["state"], now["reason"]))
            if now["state"] == "idle":
                break
            if screen.windows() and (there := button("Answer")):
                rang = round(time.monotonic() - launched, 1)
                break
            time.sleep(0.1)
        say("rings:", rang, "Bo sees:", story)
        shot(f"rings-{number + 1}")
        if rang:
            there[-1].click_input()
            say("answered:", answers(call))
            time.sleep(2)
            shot(f"answered-{number + 1}")
            say("still there after 2 s:", state(call)["state"])
        if call:
            over(call)


@step("the other way, right after a start")
def _():
    leave()
    time.sleep(3)
    launched = launch()
    screen.window(60)
    screen.chat("Bo Lindgren")
    while time.monotonic() - launched < 40 and not (there("call") and there("call")[0].is_enabled()):
        time.sleep(0.1)
    click("call")
    time.sleep(0.7)
    yes = [b for b in button("Call") if (b.element_info.automation_id or "").endswith("QPushButton")]
    if yes:
        yes[0].click_input()
    say("called", round(time.monotonic() - launched, 1), "s after the start")
    began, now = time.monotonic(), {"state": "idle"}
    while time.monotonic() - began < 40 and now["state"] == "idle":
        now = state()
        time.sleep(0.05)
    say("rings at Bo after", round(time.monotonic() - began, 1), "s:", now["state"], now.get("direction"))
    shot("calls-bo")
    if now["state"] != "idle":
        bo.ask("call_accept", call_id=now["call_id"])
        say("answered:", answers(now["call_id"]))
        time.sleep(2)
        shot("bo-answered")
        say("still there after 2 s:", state(now["call_id"])["state"])
        over(now["call_id"])


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
