#!/usr/bin/env python3
"""Exercise the signed preview on fresh silent szlan* API 35 emulators.
Start unlocked with a disposable PIN set on the receiver and instant power-button lock.
No PIN is read, set, entered or saved here. Leave notifications at their default volume
and use emulator -no-audio. End with the receiver still behind its secure keyguard.
"""
import hashlib
import re
import runpy
import sys
import time
import uuid
from pathlib import Path

lan = runpy.run_path(str(Path(__file__).with_name("check-lan.py")))
Phone, both, find, tap = (lan[k] for k in ("Phone", "both", "find", "tap"))
APP, APK = lan["APP"], lan["APK"]


def expect(test, label, timeout=12):
    end = time.monotonic() + timeout
    while not test():
        if time.monotonic() > end:
            raise AssertionError(label)
        time.sleep(.25)


def notification(d):
    return d.shell("dumpsys notification --noredact | grep -E 'NotificationRecord.*id=5379 |mSoundNotificationKey='")


def foreground_clear(d):
    # Never search the historical notification archive for live records.
    active = d.shell("dumpsys notification").split("Notification List:", 1)[-1].split("  Snoozed notifications:", 1)[0]
    return not service(d) and not any(
        "NotificationRecord(" in line and f"pkg={APP} " in line and "id=5378 " in line
        for line in active.splitlines()
    )


def service(d):
    return d.shell("dumpsys activity services " + APP + " | grep 'foregroundId=5378' || true")


def focus(d):
    return d.shell("dumpsys window | grep mCurrentFocus")


def locked(d, covered=False):
    state = d.shell("dumpsys window policy")
    return ("showing=true" in state and "secure=true" in state and
            "occluded=" + str(covered).lower() in state)


def idle(d):
    status = service(d)
    return "foregroundId=5378" in status and "types=0x40000000 " in status and "id=5379 " not in notification(d)


def no_capture(d):
    pid = d.shell("pidof " + APP)
    assert pid.isdigit()
    assert not re.search(r"(?m)^\s*yes\s+\d+\s+" + pid + r"\s+", d.shell("dumpsys media.audio_flinger"))


def ring(a, b):
    expect(lambda: idle(b), "monitor missing before call")
    a.press("Direct voice call")
    a.press("Call")
    start = time.monotonic()
    expect(lambda: f"mSoundNotificationKey=0|{APP}|5379|" in notification(b), "no Android ringtone")
    elapsed = time.monotonic() - start
    record = notification(b)
    assert all(s in record for s in ("incoming-calls", "category=call", "importance=4", "INSISTENT", "actions=2")), record
    status = service(b)
    assert "foregroundId=5378" in status and "types=0x40000000 " in status
    no_capture(b)
    print("PASS Android ringtone, no capture, observed after %.2fs" % elapsed, flush=True)


def shade(b, button, caller=None):
    b.shell("cmd statusbar expand-notifications")
    time.sleep(.6)
    nodes = b.screen()
    # Android decorates CallStyle actions with icons and Unicode bidi controls.
    controls = {s: next((n for n in nodes if s in n["text"]), None) for s in ("Decline", "Answer")}
    assert all(controls.values()), "missing call actions"
    if caller is not None:
        assert any(caller in n["text"] + n["content-desc"] for n in nodes), "missing caller name"
    b.shell(tap(controls[button]))


def connected(a, b, keyguard):
    left, right = both(lambda d: d.wait("Mute"), a, b)
    assert find(left, "Direct · Local network")
    if keyguard:
        assert locked(b, covered=True) and not find(right, a.name)
    else:
        assert find(right, "Direct · Local network")
    for src, dst in ((a, b), (b, a)):
        assert re.search(r"udp +ESTAB.*" + re.escape(dst.ip) + r":\d+", src.shell("ss -tun 2>/dev/null"))
        assert "types=0x40000080 " in service(src)
    assert "id=5379 " not in notification(b)
    if not keyguard:
        b.shell("input keyevent HOME")
        time.sleep(.8)
    before = both(Phone.audio, a, b)
    time.sleep(2)
    after = both(Phone.audio, a, b)
    delta = [[y - x for x, y in zip(old, new)] for old, new in zip(before, after)]
    assert min(map(min, delta)) > 24000, delta
    print("PASS direct UDP, advancing capture/playback", delta, flush=True)


def ended(a, b, keyguard, declined=False):
    # A visible inbox needs no foreground service. The hidden receiver
    # keeps its direct listener without microphone access.
    expect(lambda: foreground_clear(a) and idle(b), "leftover call notification or microphone service")
    expect(lambda: APP not in focus(b), "call activity still visible")
    if keyguard:
        expect(lambda: locked(b), "keyguard not restored")
    no_capture(b)
    if declined:
        dialog = a.wait("Call wasn’t answered.")
        a.shell(tap(find(dialog, "OK")))
    a.wait("Direct voice call")
    assert "5379|" not in notification(b)


def upgrade_listener(b):
    b.shell("input keyevent HOME")
    expect(lambda: idle(b) and APP not in focus(b), "old listener inactive")
    old = b.shell("pidof " + APP)
    assert old.isdigit()
    assert "Success" in b.adb("install", "-r", "--no-incremental", str(APK))
    expect(lambda: idle(b) and b.shell("pidof " + APP) != old, "listener missing after update", 20)
    assert APP not in focus(b)
    assert "friends.restarted" not in b.shell("dumpsys notification | grep 'NotificationRecord.*friends.restarted' || true")
    assert "ReachableService" not in b.shell("dumpsys activity services " + APP + " | grep 'ServiceRecord.*ReachableService' || true")
    no_capture(b)
    print("PASS update restored one listener without a false restart warning, launcher or capture", flush=True)


def upgrade_visible(a, b):
    # Reopen immediately to race ACTION_MY_PACKAGE_REPLACED against
    # onResume. A queued foreground-service start must be acknowledged
    # even if the launcher has taken over before the service callback.
    assert "Success" in a.adb("install", "-r", "--no-incremental", str(APK))
    a.start()
    a.wait("New message", 20)
    pid = a.shell("pidof " + APP)
    assert pid.isdigit()
    a.press(b.name)
    a.wait("Direct voice call")
    expect(lambda: foreground_clear(a), "Idle card left after immediate relaunch")
    return pid


def background(a, b):
    upgrade_listener(b)
    relaunched = upgrade_visible(a, b)
    # Go past the Friends helper's 20-second background grace period.
    time.sleep(23)
    assert APP not in focus(b)
    assert a.shell("pidof " + APP) == relaunched and foreground_clear(a), "Relaunch crashed or leaked idle status"
    print("PASS immediate relaunch after upgrade stayed open without an idle notification", flush=True)
    ring(a, b)
    assert APP not in focus(b)
    shade(b, "Decline", a.name)
    b.shell("cmd statusbar collapse")
    ended(a, b, False, declined=True)
    print("PASS notification decline without opening app", flush=True)
    ring(a, b)
    shade(b, "Answer", a.name)
    connected(a, b, False)
    a.press("End call")
    ended(a, b, False)
    print("PASS notification answer, Home during audio, remote hangup", flush=True)


def lockscreen(a, b):
    for index, action in enumerate(("Cancel", "Decline", "Answer")):
        b.shell("input keyevent 223")
        expect(lambda: locked(b) and "mWakefulness=Asleep" in b.shell("dumpsys power"), "not securely asleep")
        if index == 0:
            time.sleep(23)
        ring(a, b)
        expect(lambda: "IncomingCallActivity" in focus(b) and locked(b, covered=True), "no secure call window")
        nodes = b.wait("Answer")
        assert find(nodes, "Decline") and find(nodes, "SZ Chat")
        assert all(a.name not in n["text"] + n["content-desc"] for n in nodes)
        assert "mWakefulness=Awake" in b.shell("dumpsys power")
        if action == "Cancel":
            a.press("End call")
        else:
            b.shell(tap(find(nodes, action)))
            if action == "Answer":
                connected(a, b, True)
                a.press("End call")
        ended(a, b, True, declined=action == "Decline")
        print("PASS secure lock, wake,", action, "and keyguard restored", flush=True)


if __name__ == "__main__":
    if not __debug__ or len(sys.argv) != 3 or sys.argv[1] == sys.argv[2]:
        sys.exit("Use python3 tools/check-ringing.py with two distinct disposable emulator serials")
    suffix = uuid.uuid4().hex[:4]
    a, b = Phone(sys.argv[1], "Alpha" + suffix), Phone(sys.argv[2], "Bravo" + suffix)
    assert "secure=true" in b.shell("dumpsys window policy"), "Set a PIN on the disposable receiver first"
    print("APK", hashlib.sha256(APK.read_bytes()).hexdigest(), flush=True)
    lan["pair"](a, b)
    lan["call"](a, b)
    expect(lambda: foreground_clear(a) and foreground_clear(b), "idle service left in visible app")
    background(a, b)
    lockscreen(a, b)
