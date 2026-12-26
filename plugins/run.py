#!/usr/bin/env python3
"""Keep one connected app's bridge running: takes its messages in and sends them to the connected devices."""
import argparse
import os
from pathlib import Path
import signal
import sqlite3
import subprocess
import sys
import time

import base
import bridge
import friends_sink


def stop(child):
    child.terminate()
    try:
        child.wait(30)
    except subprocess.TimeoutExpired:
        child.kill()
        child.wait()


def run(folder, args):
    delay = 1
    while True:
        began = time.monotonic()
        child = subprocess.Popen([sys.executable, "-B", str(base.HERE / "hub.py"), "--base", str(folder.path),
                                  "--helper", str(args.helper), "--host", args.host, "--port", str(args.port)])
        try:
            child.wait()
        finally:
            if child.poll() is None:
                stop(child)
        delay = 1 if time.monotonic() - began > 60 else min(delay * 2, 60)
        print(f"The bridge stopped. Starting it again in {delay} s.", flush=True)
        time.sleep(delay)


def main():
    os.umask(0o077)
    base.time_log()
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", required=True, help="private folder for this app, for example ~/.sz-example")
    parser.add_argument("--source", help="the app's ID, for example my-chat. Only needed the first time")
    parser.add_argument("--name", help="the app's name as shown in SZ Chat. Only needed the first time")
    parser.add_argument("--helper", type=Path, default=base.HELPER, help="szchat-helper, if not in Applications")
    parser.add_argument("--host", default=bridge.HOST, help="address to listen on, if not only this computer")
    parser.add_argument("--port", type=int, default=bridge.PORT, help="local port the source sends to")
    args = parser.parse_args()

    def end(*_):
        raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, end)
    try:
        folder = base.Base(args.base, create=True)
        about = folder.prepare(args.source, args.name)
        only = folder.lock("run")
        if not only:
            print("Waiting: this app's bridge or a code for it is already open.", flush=True)
            while not only:
                only = folder.lock("run", wait=5)
            about = folder.load()
        reach = bridge.HOST if args.host == "0.0.0.0" else args.host
        folder.save(dict(about, host=reach, port=args.port))
        print(f"{about['name']} is running on port {args.port}.", flush=True)
        run(folder, args)
    except KeyboardInterrupt:
        pass
    except (base.Problem, friends_sink.SinkError, OSError, ValueError, sqlite3.Error) as problem:
        sys.exit(str(problem))


if __name__ == "__main__":
    main()
