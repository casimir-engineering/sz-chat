"""Drive a paired, isolated simulator and AVD. See README.md. Never run against personal accounts."""
import argparse
import json
from pathlib import Path
import re
import runpy
import subprocess
import time
import uuid

if not __debug__:
    raise SystemExit("Assertions required")
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--simulator", required=True)
parser.add_argument("--android", required=True)
parser.add_argument("--video", action="store_true")
parser.add_argument("--loopback", action="store_true", help="Use an isolated ADB TCP connection")
parser.add_argument("--pair", action="store_true", help="Pair two new test accounts over the loopback bridge")
parser.add_argument("--cold-call", action="store_true", help="Call from iOS first, before any message")
args = parser.parse_args()
root = Path(__file__).resolve().parents[4]
lan = runpy.run_path(str(root / "android/TMessagesProj_AppFriends/tools/check-lan.py"))


def simctl(*cmd):
    return subprocess.check_output(["xcrun", "simctl", *cmd], text=True).strip()


devices = json.loads(simctl("list", "devices", "booted", "-j"))["devices"]
assert any(d["udid"] == args.simulator and d["name"].startswith("SZ Chat Interop ")
           for os_id, group in devices.items() if ".iOS-" in os_id for d in group)
base = Path(simctl("get_app_container", args.simulator, lan["APP"] + ".interop", "data")) / "tmp"
assert re.fullmatch(r"emulator-\d+", args.android)
# Use the same UI and AudioFlinger probes as the Android-only LAN test, without reinstalling.
phone = lan["Phone"].__new__(lan["Phone"])
phone.serial, phone.name = args.android, "CrossAndroid"
assert phone.adb("emu", "avd", "name").splitlines()[0].startswith("szlan")
assert phone.shell("getprop ro.kernel.qemu") == "1"


def state():
    return json.loads((base / "interop-out").read_text())


def wait(predicate, timeout=24):
    start = time.monotonic()
    while time.monotonic() - start < timeout:
        if predicate():
            return round(time.monotonic() - start, 2)
        time.sleep(.2)
    raise AssertionError(("timeout", state()["state"], state()["transport"]))


def command(op, value=""):
    token = uuid.uuid4().hex
    pending = base / "interop-in"
    assert not pending.exists()
    tmp = base / token
    tmp.write_text(json.dumps(dict(op=op, id=conversation, value=value, token=token)))
    tmp.replace(pending)
    wait(lambda: state()["request"] == token, 5)
    time.sleep(.3)
    assert state()["reply"] in ("", "ok")


def check_pair():
    if not args.loopback:
        assert not any(phone.serial in row for row in phone.adb("forward", "--list").splitlines())
    assert state()["state"] == "idle"
    if args.loopback:
        wait(lambda: state()["peerVerified"] and not state()["pushScope"])
    else:
        wait(lambda: state()["pushScope"])
    wait(lambda: len(state()["rows"]) == 1)


def message():
    return "interop" + uuid.uuid4().hex[:10]


def send_android(text):
    nodes = phone.wait("Direct voice call")
    field = next(i for i in nodes if i["class"].endswith("EditText"))
    phone.shell(lan["tap"](field) + ";sleep .25;input text " + text)
    phone.press("Send")


def alerts(count):
    command("alerts")
    wait(lambda: state()["alerts"] != -1, 5)
    assert state()["alerts"] == count, ("private iOS alerts", state()["alerts"], count)


def messages():
    command("open")
    time.sleep(1)
    alerts(0)
    command("close")
    text = message()
    send_android(text)
    def arrived():
        command("alerts")
        assert state()["alerts"] != -2, "Unexpected iOS alert content"
        return state()["alerts"] == 1
    print("iOS private message notification observed after", wait(arrived), "s", flush=True)
    command("open")
    wait(lambda: text in state()["messages"])
    alerts(0)
    text = message()
    send_android(text)
    wait(lambda: text in state()["messages"])
    time.sleep(1)
    alerts(0)
    text = message()
    command("chat", text)
    phone.wait(text)
    print("PASS messages both ways, private iOS alert, withdrawal and focused suppression", flush=True)


def media():
    phone.wait("Mute")
    initial = phone.audio()
    first = state()
    for _ in range(5):
        time.sleep(2)
        last = state()
        expected = ("lan", "TCP") if args.loopback else ("internet", "ICE")
        actual = last["route"], last["transport"]
        assert last["state"] == "active" and actual == expected, (last["state"], actual, expected)
    delta = [b - a for a, b in zip(initial, phone.audio())]
    counts = [last[k] - first[k] for k in ("tx", "rx", "nonzero")]
    print("Android capture/playback frames", delta, "iOS sent/decoded/nonzero packets", counts, flush=True)
    assert min(delta) > 380000 and min(counts[:2]) > 390


def picture(kind):
    initial = state()["pictures"]
    def decoded():
        s = state()
        return s["viewing"] and s["remote"] == kind and s["pictures"] - initial >= 24
    wait(decoded, 40)
    print("PASS iOS auto-view and decode", kind, flush=True)


def video():
    wait(lambda: state()["canShare"])
    phone.press("Start video")
    phone.wait("Stop video")
    picture("camera")
    command("camera")
    lan["rendered"](phone, "camera", 0)
    command("stop")
    phone.press("Stop video")
    phone.wait("Start video")
    command("screen")
    lan["rendered"](phone, "screen", 0, 40)
    command("stop")
    lan["start_screen"](phone)
    picture("screen")
    phone.press("Stop sharing")


def records():
    return phone.shell("dumpsys notification --noredact").split("Notification List:", 1)[-1].split(
        "  Snoozed notifications:", 1)[0]


def call_record():
    return next((line for line in records().splitlines() if "id=5379 " in line and lan["APP"] in line), "")


def call(from_ios, cold=False):
    check_pair()
    print("Starting route", state()["rows"][0]["route"] or "none", flush=True)
    if from_ios:
        phone.shell("input keyevent HOME")
        time.sleep(3)
        if not cold:
            text = message()
            command("chat", text)
            print("Android message notification observed after", wait(lambda: text in records()), "s", flush=True)
        assert not call_record()
        started = time.monotonic()
        command("dial")
        wait(call_record)
        print("Android call notification observed after", round(time.monotonic() - started, 2), "s", flush=True)
        line = call_record()
        assert "category=call" in line and "actions=2" in line
        phone.shell("cmd statusbar expand-notifications")
        time.sleep(.4)
        phone.press("Answer", 15)
    else:
        phone.press("Direct voice call")
        phone.press("Call")
        wait(lambda: state()["state"] == "incoming")
        command("answer")
    wait(lambda: state()["state"] == "active")
    media()
    if from_ios:
        command("end")
        wait(lambda: not call_record())
        # Android returns to the launcher if the incoming call started there.
        phone.start()
        nodes = phone.screen()
        if not lan["find"](nodes, "Direct voice call"):
            phone.press("CrossIOS")
    else:
        if args.video:
            video()
        phone.press("End call")
    wait(lambda: state()["state"] == "idle")
    phone.wait("Direct voice call")
    print("PASS", "iOS to background Android" if from_ios else "Android to iOS", flush=True)



def pair_local():
    global conversation
    assert args.loopback and not state()["rows"] and not state()["pushScope"]
    assert lan["find"](phone.wait("Visible nearby"), "Stop")
    conversation = ""
    command("name")
    command("quiet")
    command("near")
    wait(lambda: services.refresh() and state()["nearby"] == 1)
    command("ask")
    wait(lambda: state()["peerVerified"])
    conversation = state()["rows"][0]["conversation_id"]
    command("open")
    wait(lambda: state()["comparison"])
    phone.press("Compare")
    digits = re.sub(r"[^0-9]", "", state()["comparison"])
    assert len(digits) == 6 and any(
        digits == re.sub(r"[^0-9]", "", n["text"] or n["content-desc"])
        for n in phone.wait("Accept CrossIOS")), "Comparison codes differ"
    phone.press("Accept CrossIOS")
    wait(lambda: services.refresh() and state()["canSend"])
    phone.press("Stop")
    phone.press("Chats")
    phone.press("CrossIOS")
    phone.wait("Direct voice call")
    print("PASS Nearby account pairing and verified comparison codes", flush=True)


services = None
conversation = ""
try:
    if args.loopback:
        from avd_service import LocalServices
        assert not state()["pushScope"] and (base / "interop-host-services").exists()
        services = LocalServices(phone, base)
        if args.pair:
            pair_local()
        wait(services.refresh)
    check_pair()
    conversation = state()["rows"][0]["conversation_id"]
    assert conversation and lan["find"](phone.wait("Direct voice call"), "CrossIOS")
    if args.cold_call:
        call(True, cold=True)
    messages()
    call(False)
    call(True)
finally:
    try:
        if conversation and state()["state"] != "idle":
            command("end")
    finally:
        if services:
            services.close()
