#!/usr/bin/env python3
"""Start run.py for one connected app at every login of this Mac, or stop doing so."""
import argparse
import hashlib
import os
from pathlib import Path
import plistlib
import subprocess
import sys

import base
import bridge


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", required=True, help="the folder given to connect.py")
    parser.add_argument("--helper", type=Path, default=base.HELPER)
    parser.add_argument("--host", default=bridge.HOST)
    parser.add_argument("--port", type=int, default=bridge.PORT)
    parser.add_argument("--remove", action="store_true", help="stop it and do not start it again")
    parser.add_argument("--print", action="store_true", dest="show", help="only show what would be installed")
    args = parser.parse_args()
    try:
        folder = base.Base(args.base)
    except base.Problem as problem:
        sys.exit(str(problem))
    source = folder.load().get("source")
    if not source:
        sys.exit("Run connect.py first.")
    label = f"app.shenzhen.szchat.bridge.{source}"
    plist = Path.home() / "Library/LaunchAgents" / f"{label}.plist"
    # The same app from another folder: a second server on this Mac must not take the place of the first, and keeps its own entry.
    own = f"{label}.{hashlib.sha256(str(folder.path).encode()).hexdigest()[:8]}"
    if plist.with_name(f"{own}.plist").exists() or (
            plist.exists() and str(folder.path) not in plistlib.loads(plist.read_bytes())["ProgramArguments"]):
        label, plist = own, plist.with_name(f"{own}.plist")
    domain = f"gui/{os.getuid()}"
    data = plistlib.dumps(dict(
        Label=label, RunAtLoad=True, KeepAlive=True, ThrottleInterval=30, ExitTimeOut=80,
        ProgramArguments=[sys.executable, "-B", str(base.HERE / "run.py"), "--base", str(folder.path),
                          "--helper", str(args.helper), "--host", args.host, "--port", str(args.port)],
        StandardOutPath=str(folder.path / "run.log"), StandardErrorPath=str(folder.path / "run.log")))
    if args.show:
        print(data.decode())
        return
    subprocess.run(["launchctl", "bootout", f"{domain}/{label}"], stderr=subprocess.DEVNULL)
    if args.remove:
        plist.unlink(missing_ok=True)
        print("Removed. It no longer starts by itself.")
        return
    plist.parent.mkdir(exist_ok=True)
    plist.write_bytes(data)
    subprocess.run(["launchctl", "bootstrap", domain, str(plist)], check=True)
    print(f"Installed. It runs now and at every login. Log: {folder.path / 'run.log'}")


if __name__ == "__main__":
    main()
