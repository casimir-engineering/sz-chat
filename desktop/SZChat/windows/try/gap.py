"""A call whose other side is silent for a while: what the window says, the quiet tone, that the call goes on, and what stands there when it doesn't.
The computer has a virtual sound cable: what the app plays is recorded from there.

gap.py <new installer> <helper> <folder>"""

import array
import base64
import ctypes
import math
import os
import pathlib
import subprocess
import sys

sys.argv = [sys.argv[0], sys.argv[1], *sys.argv[1:4]]
source = pathlib.Path(__file__).with_name("translate.py").read_text(encoding="utf-8")
exec(compile(source[source.index("import os"):source.index('@step("menu")')], "translate.py", "exec"))
import imageio_ffmpeg

PACKET = base64.b64encode(b"\1\0" * 960).decode()
RATE = 48000
lives, state, story = threading.Event(), {}, []
lives.set()
find(text="Online", seconds=240)


def freeze(on):
    """Bo's computer stands still, as if its network were gone."""
    if on:
        lives.clear()
        time.sleep(0.5)
    call_ = ctypes.windll.ntdll.NtSuspendProcess if on else ctypes.windll.ntdll.NtResumeProcess
    call_(ctypes.c_void_p(int(bo.process._handle)))
    if not on:
        lives.set()


def talk(call):
    while True:
        lives.wait()
        now = bo.ask("call_poll", call_id=call, **({"audio": PACKET} if state.get("state") == "active" else {}))
        about = {k: now.get(k) for k in ("state", "interrupted", "reason")}
        if not story or story[-1][1] != about:
            story.append((round(time.monotonic() - began, 1), about))
        state.clear()
        state.update(now)
        if now["state"] == "idle":
            return
        time.sleep(0.01)


def texts():
    return [w.element_info.name for w in parts() if w.is_visible() and w.element_info.name]


def watch(words, seconds, there=True):
    began_ = time.monotonic()
    while time.monotonic() - began_ < seconds:
        if any(words in t for t in texts()) == there:
            return round(time.monotonic() - began_, 1)
        time.sleep(0.1)
    return None


def microphone():
    done = subprocess.run([imageio_ffmpeg.get_ffmpeg_exe(), "-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"], capture_output=True)
    lines = [l for l in done.stderr.decode(errors="replace").splitlines() if "(audio)" in l]
    print("sound devices:", lines, flush=True)
    return lines[0].split('"')[1]


def record(name, seconds):
    path = work / name
    return path, subprocess.Popen([imageio_ffmpeg.get_ffmpeg_exe(), "-v", "error", "-y", "-f", "dshow", "-i", "audio=" + device, "-t", str(seconds),
                                   "-ac", "1", "-ar", str(RATE), "-f", "s16le", str(path)], stdin=subprocess.DEVNULL)


def notes(path):
    """When each of the two notes sounds, and how loud, in steps of 20 ms."""
    samples, step_, found = array.array("h", path.read_bytes()[:-1 if path.stat().st_size % 2 else None]), RATE // 50, []
    for at in range(0, len(samples) - step_, step_):
        part = samples[at:at + step_]
        level = {}
        for hertz in (620, 480):
            real = sum(s * math.cos(2 * math.pi * hertz * i / RATE) for i, s in enumerate(part))
            imag = sum(s * math.sin(2 * math.pi * hertz * i / RATE) for i, s in enumerate(part))
            level[hertz] = 2 * math.hypot(real, imag) / step_
        best = max(level, key=level.get)
        if level[best] < 300:
            continue
        if found and found[-1][0] == best and at / RATE - found[-1][2] < 0.05:
            found[-1][2], found[-1][3] = at / RATE, max(found[-1][3], level[best])
        else:
            found.append([best, at / RATE, at / RATE, level[best]])
    return [(hertz, round(a, 2), round(b - a + 0.02, 2), round(loud)) for hertz, a, b, loud in found], max(map(abs, samples), default=0), round(len(samples) / RATE, 1)


device = microphone()
call = bo.ask("call_start", conversation_id=chat)["call_id"]
talking = threading.Thread(target=talk, args=(call,), daemon=True)
talking.start()


@step("a gap of eight seconds")
def _():
    find(text="Answer", seconds=30, kind="Button").click_input()
    time.sleep(8)
    say("Bo:", state.get("state"), story)
    shot("in-call")
    path, recording = record("gap.raw", 22)
    time.sleep(3)
    freeze(True)
    said = watch("Reconnecting…", 8)
    say("“Reconnecting…” after", said, "s:", [t for t in texts() if "Reconnecting" in t])
    shot("reconnecting")
    time.sleep(max(0, 8 - (said or 8)))
    freeze(False)
    gone = watch("Reconnecting…", 15, there=False)
    say("gone again after", gone, "s; Bo:", story)
    time.sleep(3)
    shot("goes-on")
    recording.wait(40)
    say("notes (pitch, at, length, level), loudest, seconds:", notes(path))
    if said is None or gone is None or state.get("state") != "active":
        failed.append("the short gap")


@step("a gap that lasts")
def _():
    path, recording = record("lost.raw", 45)
    time.sleep(2)
    freeze(True)
    time.sleep(4)
    click(text="Back to chats")
    time.sleep(1)
    shot("strip")
    say("above the chats:", [t for t in texts() if "Reconnecting" in t])
    ended = watch("The connection was lost", 45)
    say("the sentence after", ended, "s:", [t for t in texts() if "connection was lost" in t])
    shot("lost")
    recording.wait(60)
    found, loudest, seconds = notes(path)
    say("notes in all", len(found), "first", found[:4], "last", found[-3:], "loudest", loudest, "of", seconds, "s")
    time.sleep(1)
    say("now there:", [t for t in texts() if "connection was lost" in t or "Reconnecting" in t])
    freeze(False)
    talking.join(20)
    say("Bo:", story)
    shot("after")
    if ended is None:
        failed.append("the lasting gap")


say("FAILED: " + ", ".join(failed) if failed else "all steps done")
os._exit(1 if failed else 0)
