"""The files of one connected app, shared by connect.py and run.py."""
import base64
import fcntl
import json
import os
from pathlib import Path
import stat
import sys
import tempfile
import threading
import time

HERE = Path(__file__).resolve().parent
HELPER = Path("/Applications/SZ Chat.app/Contents/MacOS/szchat-helper")
sys.path.insert(0, str(HERE / "friends-sink"))

import bridge  # noqa: E402
import friends_sink  # noqa: E402


class Problem(Exception):
    """Something the person who ran the command can act on."""


class Log:
    """Every line begins with when it was written."""
    def __init__(self, out):
        self.out, self.line, self.lock = out, "", threading.Lock()

    def write(self, text):
        with self.lock:
            *lines, self.line = (self.line + text).split("\n")
            for line in lines:
                self.out.write(f"{time.strftime('%Y-%m-%d %H:%M:%S')} {line}\n")
        return len(text)

    def flush(self):
        self.out.flush()

    def __getattr__(self, name):
        return getattr(self.out, name)


def time_log():
    """In a log file, not for someone who started it by hand."""
    for name in ("stdout", "stderr"):
        if not getattr(sys, name).isatty():
            setattr(sys, name, Log(getattr(sys, name)))


class Base:
    def __init__(self, path, create=False):
        self.path = Path(path).expanduser().absolute()
        if create:
            self.path.mkdir(mode=0o700, parents=True, exist_ok=True)
        if not self.path.is_dir() or self.path.is_symlink():
            raise Problem(f"{self.path} is not a folder. Start the bridge first.")
        info = self.path.stat()
        if info.st_uid != os.getuid() or stat.S_IMODE(info.st_mode) & 0o077:
            raise Problem(f"Other users can open {self.path}. Run: chmod 700 '{self.path}'")
        self.key, self.queue, self.sender = (self.path / n for n in ("key", "queue", "sender"))
        self.file, self.codes_key = self.path / "connection.json", self.path / "codes.key"

    def load(self):
        try:
            return json.loads(self.file.read_text())
        except FileNotFoundError:
            return {}

    def prepare(self, source=None, name=None):
        """What this folder is for, set the first time; its key, made the first time."""
        about = self.load()
        if about and source and about["source"] != source:
            raise Problem(f"This folder belongs to {about['source']}. Use another --base for {source}.")
        if not about:
            if not source or not name:
                raise Problem("Add --source and --name the first time, for example: --source my-chat --name Example")
            if not bridge.SLUG.fullmatch(source):
                raise Problem("--source may hold letters, digits, dots, hyphens and underscores.")
            about = dict(source=source, name=friends_sink.safe_text(name.strip(), "name", 80))
            self.save(about)
        for key in (self.key, self.codes_key):
            if not key.exists():
                bridge.new_key(key)
        friends_sink.init_profile(str(self.sender))
        return about

    def read_codes_key(self):
        """As it is written in codes.key."""
        return base64.urlsafe_b64encode(bridge.read_key(self.codes_key)).rstrip(b"=")

    def save(self, connection):
        fd, name = tempfile.mkstemp(dir=self.path, prefix=".connection.")  # mode 0600
        with os.fdopen(fd, "w") as f:
            json.dump(connection, f)
        os.replace(name, self.file)

    def lock(self, name, wait=0):
        """An open file holding the lock until it is closed, or None."""
        file = open(self.path / f"{name}.lock", "a")
        end = time.monotonic() + wait
        while True:
            try:
                fcntl.flock(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
                return file
            except BlockingIOError:
                if time.monotonic() >= end:
                    file.close()
                    return None
                time.sleep(0.1)
