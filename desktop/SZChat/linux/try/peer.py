"""Another person or device on the same computer: a helper of its own, with a throwaway profile, driven directly."""

import asyncio
import atexit
import json
import os
import pathlib
import queue
import sqlite3
import subprocess
import threading
import time


class Pipe(asyncio.Protocol):
    def __init__(self, frames):
        self.frames, self.rest = frames, b""

    def connection_made(self, transport):
        self.transport = transport

    def data_received(self, data):
        *lines, self.rest = (self.rest + data).split(b"\n")
        for line in filter(None, lines):
            self.frames.put(json.loads(line))

    def connection_lost(self, error):
        self.frames.put(None)


class Peer:
    def __init__(self, helper, root, name, more=()):
        self.more = list(more) + os.environ.get("PEER_MORE", "").split()
        self.name, self.count, self.views, self.frames, self.alerts = name, 0, {}, queue.Queue(), []
        self.state = pathlib.Path(root) / name / "SZChat" / "Friends"
        self.state.mkdir(parents=True, exist_ok=True)
        for folder in (self.state, self.state.parent):
            folder.chmod(0o700)
        env = {k: v for k, v in os.environ.items() if not k.upper().startswith(("SZFRIENDS_", "FRIENDS_"))}
        env["SZFRIENDS_STATE_DIR"] = str(self.state)
        address = self.state / "ipc" / "helper.sock"
        address.unlink(missing_ok=True)
        self.process = subprocess.Popen([str(helper)], env=env, stdin=subprocess.DEVNULL,
                                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        atexit.register(self.process.kill)
        until = time.monotonic() + 30
        while not address.exists():
            assert self.process.poll() is None and time.monotonic() < until, (name, "did not start", self.process.poll())
            time.sleep(0.05)
        self.connect(address)
        self.ask("activate")

    def connect(self, address):
        self.loop = asyncio.new_event_loop()
        threading.Thread(target=self.loop.run_forever, daemon=True).start()
        time.sleep(0.2)
        connected = asyncio.run_coroutine_threadsafe(
            self.loop.create_unix_connection(lambda: Pipe(self.frames), str(address)), self.loop)
        self.pipe = connected.result(10)[1]
        self.send(dict(type="hello", id="0", protocol=dict(major=1, minor=0, min_major=1),
                       client=dict(app_id="app.shenzhen.szchat", app_name="SZ Chat", app_version="0.5.0",
                                   toolkit="qt6", reveal_in="Files", pid=os.getpid()),
                       embedded_helper=None,
                       capabilities=["drop.files", "nearby.found", "nearby.requests", "files.private", "groups",
                                     "transfers.progress", "calls.direct", "szchat.notifications", "notifications.focus"] + self.more,
                       open_formats=["txt"], locale="en"))
        assert self.next(time.monotonic() + 15)["type"] == "welcome"

    def send(self, payload):
        line = json.dumps(payload, separators=(",", ":")).encode() + b"\n"
        self.loop.call_soon_threadsafe(self.pipe.transport.write, line)

    def next(self, until):
        try:
            frame = self.frames.get(timeout=max(0, until - time.monotonic()))
        except queue.Empty:
            raise TimeoutError(self.name) from None
        assert frame is not None, (self.name, "left", self.process.poll())
        if frame["type"].startswith("szchat."):
            self.alerts.append(frame)
        if frame["type"] == "snapshot":
            self.views[frame["subscription"]] = frame["data"]
        return frame

    def ask(self, kind, seconds=20, **fields):
        self.count += 1
        key = f"p{self.count}"
        self.send(dict(fields, type=kind, id=key))
        until = time.monotonic() + seconds
        while True:
            frame = self.next(until)
            if frame.get("re") == key:
                assert frame["ok"], (self.name, kind, frame.get("error"))
                return frame.get("result") or {}

    def sub(self, view, **params):
        return self.ask("subscribe", view=view, params=params)["subscription"]

    def wait(self, key, wanted, seconds=60):
        until = time.monotonic() + seconds
        while key not in self.views or not wanted(self.views[key]):
            try:
                self.next(until)
            except TimeoutError:
                print(self.name, "still:", json.dumps(self.views.get(key), ensure_ascii=False)[:3000], flush=True)
                raise
        return self.views[key]

    def friends_id(self, seconds=60):
        """The ID that the host keeps for this profile; the one shown before may still change."""
        until = time.monotonic() + seconds
        while time.monotonic() < until:
            base = sqlite3.connect(f"file:{(self.state / 'friends.sqlite').as_posix()}?mode=ro", uri=True)
            try:
                if found := base.execute("SELECT friends_id FROM profile WHERE friends_id_state > 0").fetchone():
                    return found[0]
            finally:
                base.close()
            time.sleep(0.3)
        raise TimeoutError("the host never confirmed the ID")

    def stop(self):
        self.loop.call_soon_threadsafe(self.pipe.transport.close)
        try:
            self.process.wait(8)
        except subprocess.TimeoutExpired:
            self.process.kill()
