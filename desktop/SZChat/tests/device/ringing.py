"""Exercise the actual Qt incoming call UI, with synthetic disposable peers only."""
import json
import os
from pathlib import Path
import queue
import shutil
import subprocess
import sys
import tempfile
import threading
import time

if not __debug__:
    raise SystemExit("Checks require assertions")
if "--loopback" in sys.argv:
    os.environ.setdefault("ANDROID_SERIAL", "unused")
elif not os.environ.get("ANDROID_SERIAL"):
    raise SystemExit("Select an Android device with ANDROID_SERIAL")
from check import BIN, Peer, Test


def exercise(t, caller, executable):
    proc = subprocess.Popen([executable, t.ab, "--ring"], stdout=subprocess.PIPE,
                            env=t.env, stderr=t.log, text=True)
    stages = queue.Queue()

    def read():
        for line in proc.stdout:
            stages.put(json.loads(line))
        stages.put(None)

    threading.Thread(target=read, daemon=True).start()

    def stage(label, ringing, stopped, call=None):
        until = time.monotonic() + 14
        while time.monotonic() < until:
            try:
                result = stages.get(timeout=.07)
            except queue.Empty:
                if call:
                    v = caller.ask("call_poll", call_id=call)
                    assert v["state"] in ("outgoing", "idle"), v["state"]
                continue
            print("Qt", result, flush=True)
            assert result == dict(stage=label, alerts=ringing, cleared=stopped), label
            return
        raise TimeoutError(label)

    try:
        stage("closed", 0, 0)
        assert caller.ask("call_poll")["state"] == "idle"
        time.sleep(1)
        one = caller.ask("call_start", conversation_id=t.ba)["call_id"]
        stage("reopened", 1, 0, one)
        assert caller.ask("call_end", call_id=one)["state"] == "idle"
        stage("cancelled", 1, 1)
        two = caller.ask("call_start", conversation_id=t.ba)["call_id"]
        assert one != two
        stage("ringing", 2, 1, two)
        # Check the sender saw the decline while Qt and its helper are
        # still connected. Process teardown must not pass as a decline.
        until = time.monotonic() + 4
        while caller.ask("call_poll", call_id=two)["state"] != "idle":
            assert time.monotonic() < until, "decline did not reach caller"
            time.sleep(.04)
        assert proc.poll() is None, "Qt exited before caller saw the decline"
        stage("declined", 2, 2)
        assert caller.ask("call_poll")["state"] == "idle"
        assert proc.wait(4) == 0
        print("PASS closed-window alert, reopen, caller cancellation, second alert and Qt decline")
    finally:
        if proc.poll() is None:
            proc.terminate()
            proc.wait(4)


with tempfile.TemporaryDirectory(dir="/tmp", prefix="szqa.") as tmp:
    temp = Path(tmp).resolve()
    binary = Path(sys.argv[1]) if len(sys.argv) > 1 and not sys.argv[1].startswith("-") else BIN / "QtDeviceChats"
    shutil.copy(binary, temp / "QtDeviceChats")
    shutil.copy(BIN / "szchat-helper", temp / "szchat-helper")
    test = Test(temp, qt=True)
    try:
        if "--loopback" in sys.argv:
            peer = Peer(test, "local", [BIN / "qa-peer", test.b],
                        dict(test.env, SZFRIENDS_STATE_DIR=str(test.b), SZFRIENDS_TEST_LOOPBACK=str(test.net)))
        else:
            test.start()
            peer = test.phone
        exercise(test, peer, temp / "QtDeviceChats")
    except Exception:
        print((temp / "logs").read_text(errors="replace")[-1000:])
        raise
    finally:
        test.cleanup()
