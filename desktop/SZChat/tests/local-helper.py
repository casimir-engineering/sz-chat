#!/usr/bin/env python3
import json
import os
from pathlib import Path
import socket
import stat
import subprocess
import sys
import tempfile
import time


def check(profile, process):
    path = profile / "ipc/helper.sock"
    deadline = time.monotonic() + 8
    while not path.exists():
        assert process.poll() is None and time.monotonic() < deadline, "Helper failed to listen"
        time.sleep(0.02)
    assert stat.S_IMODE(profile.stat().st_mode) == 0o700
    assert stat.S_IMODE(path.parent.stat().st_mode) == 0o700
    outsider = """
import socket, sys
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
    sock.settimeout(3)
    sock.connect(sys.argv[1])
    try:
        assert not sock.recv(1)
    except ConnectionResetError:
        pass
"""
    subprocess.run([sys.executable, "-c", outsider, path], check=True, timeout=5)
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
        connection.settimeout(5)
        connection.connect(str(path))
        def send(frame):
            connection.sendall(json.dumps(frame).encode() + b"\n")

        send({"type":"hello","id":"0","protocol":{"major":1,"minor":0,"min_major":1},
              "client":{"app_id":"app.shenzhen.szchat","app_name":"SZ Chat","app_version":"0.5.0",
                        "toolkit":"qt6","reveal_in":"Files","pid":os.getpid()},
              "embedded_helper":None,"capabilities":["groups","nearby.requests","nearby.found"],
              "open_formats":[],"locale":"en"})
        with connection.makefile("rb") as stream:
            welcome = json.loads(stream.readline())
            assert welcome["type"] == "welcome"
            assert "online" not in welcome["capabilities"]
            assert "groups.owner" in welcome["capabilities"]
            assert "requests" in welcome["strings"]
            for index, view in enumerate(("profile","list","nearby","groups"), 1):
                send({"type":"subscribe","id":str(index),"view":view})
                snapshot = None
                while True:
                    frame = json.loads(stream.readline())
                    if frame["type"] == "snapshot" and frame["view"] == view:
                        snapshot = frame["data"]
                    if frame.get("re") == str(index):
                        assert frame["ok"] and snapshot is not None, view
                        break
    assert process.wait(timeout=6) == 0
    keys = list((profile / "keys").iterdir())
    assert keys and all(stat.S_IMODE(key.stat().st_mode) == 0o600 for key in keys)
    assert not (profile / "notifications.jsonl").exists()


if __name__ == "__main__":
    binary = Path(sys.argv[1]).resolve()
    mode = subprocess.check_output([binary, "--version"], text=True).split()[-1]
    if mode != "local-only":
        sys.exit("Refusing to start an online helper.")
    with tempfile.TemporaryDirectory(dir="/tmp") as temp:
        profile = Path(temp).resolve() / "SZChat-Local/Friends"
        env = {k:v for k,v in os.environ.items() if not k.startswith(("SZFRIENDS_", "FRIENDS_"))}
        env.update(HOME=temp, CFFIXED_USER_HOME=temp)
        for value in ("", "relative/SZChat-Local/Friends", str(Path(temp) / "SZChat/Friends")):
            assert subprocess.run([binary], env=dict(env,SZFRIENDS_STATE_DIR=value),
                                  stderr=subprocess.DEVNULL, timeout=4).returncode == 64
        child = subprocess.Popen([binary], env=dict(env,SZFRIENDS_STATE_DIR=str(profile)))
        try:
            check(profile,child)
        finally:
            if child.poll() is None:
                child.terminate()
                child.wait(timeout=5)
    print("Isolated profile, local helper IPC, private keys and shutdown passed.")
