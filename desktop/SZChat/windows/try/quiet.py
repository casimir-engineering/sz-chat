"""A call with a microphone that is muted from the first moment: Bo's side must see that the call runs, hear nothing, and be offered no picture.

quiet.py <new installer> <helper> <folder>"""

import base64
import os
import pathlib
import subprocess
import sys

sys.argv = [sys.argv[0], sys.argv[1], *sys.argv[1:4]]
source = pathlib.Path(__file__).with_name("translate.py").read_text(encoding="utf-8")
exec(compile(source[source.index("import os"):source.index('@step("menu")')], "translate.py", "exec"))
print("installed", subprocess.run([str(new), "/VERYSILENT", "/SUPPRESSMSGBOXES"]).returncode, flush=True)
start()
time.sleep(8)
friends()
PACKET = base64.b64encode(b"\1\0" * 960).decode()
find(text="Online", seconds=240)


def press_when_there(names_, seconds, done):
    """The two clicks of the person at the window, while Bo's side goes on polling."""
    until_ = time.monotonic() + seconds
    left = list(names_)
    while left and time.monotonic() < until_:
        for b in parts(control_type="Button"):
            if b.is_visible() and b.element_info.name == left[0]:
                b.click_input()
                done.append((left.pop(0), round(time.monotonic() - began, 1)))
                break
        time.sleep(0.05)


def talk(call, seconds=16):
    """What Bo's side is told in an active call; the first seconds may hold sound from before Mute was clicked."""
    first, seen, frames, late = None, [], 0, 0
    until_ = time.monotonic() + 45
    while time.monotonic() < until_:
        now = bo.ask("call_poll", call_id=call, **({"audio": PACKET, "video_ready": True, "video_encoders": ["avc"], "video_decoders": ["avc"]} if first else {}))
        if now["state"] == "active" and first is None:
            first = time.monotonic()
        if first:
            frames += len(now.get("audio", []))
            late += len(now.get("audio", [])) if time.monotonic() - first > 6 else 0
            view = {k: now.get(k) for k in ("state", "no_media", "video_ready", "video_send_codec", "video_receive_codec")}
            if not seen or seen[-1][1] != view:
                seen.append((round(time.monotonic() - first, 1), view))
            if time.monotonic() - first > seconds:
                break
        if now["state"] == "idle":
            break
        time.sleep(0.01)
    return seen, frames, late


@step("Bo calls, the window answers and mutes")
def _():
    call, clicks = bo.ask("call_start", conversation_id=chat)["call_id"], []
    threading.Thread(target=press_when_there, args=(["Answer", "Mute"], 40, clicks), daemon=True).start()
    seen, frames, late = talk(call)
    shot("muted")
    say("clicked:", clicks)
    say("Bo is told:", seen)
    say("sound from the window, in frames:", frames, "after 6 s:", late)
    bo.ask("call_end", call_id=call)
    time.sleep(4)


@step("the window calls, Bo answers")
def _():
    click("call")
    time.sleep(0.7)
    [b for b in parts(control_type="Button") if b.element_info.name == "Call" and (b.element_info.automation_id or "").endswith("QPushButton")][0].click_input()
    now, until_ = {"state": "idle"}, time.monotonic() + 30
    while now["state"] == "idle" and time.monotonic() < until_:
        now = bo.ask("call_poll")
        time.sleep(0.05)
    clicks = []
    threading.Thread(target=press_when_there, args=(["Mute"], 30, clicks), daemon=True).start()
    bo.ask("call_accept", call_id=now["call_id"])
    seen, frames, late = talk(now["call_id"])
    shot("muted-other-way")
    say("clicked:", clicks)
    say("Bo is told:", seen)
    say("sound from the window, in frames:", frames, "after 6 s:", late)
    bo.ask("call_end", call_id=now["call_id"])


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(0)
