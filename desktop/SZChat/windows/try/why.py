"""Why two people don't find each other: what each helper holds, and whether the host answers."""

import base64
import glob
import json
import os
import pathlib
import socket
import sqlite3
import ssl
import sys
import time
import urllib.parse

crates = pathlib.Path("stack/apps/pdf/portable/friends/core-rs/crates")
listed = json.loads((crates / "szfriends-online/resources/bootstrap-hosts.json").read_text())["payload"]
for count, url in enumerate(json.loads(base64.b64decode(listed + "=="))["hosts"][0]["urls"]):
    host = urllib.parse.urlsplit(url).hostname
    try:
        began = time.monotonic()
        with socket.create_connection((host, 443), 10) as plain, ssl.create_default_context().wrap_socket(plain, server_hostname=host) as s:
            s.sendall(f"GET /v1 HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n".encode())
            print("host", count, s.version(), s.recv(12), round(time.monotonic() - began, 2), "s")
    except OSError as error:
        print("host", count, type(error).__name__)
for home in [pathlib.Path(os.environ["LOCALAPPDATA"]) / "SZChat" / "Friends", *pathlib.Path(sys.argv[1]).glob("*/SZChat/Friends")]:
    print(home, sorted(p.name for p in home.iterdir()))
    for techniques in home.glob("online-*.json"):
        print(techniques.name, techniques.stat().st_size)
    for name in glob.glob(str(home / "*.sqlite*")) + glob.glob(str(home / "*.db")):
        if name.endswith(("-wal", "-shm")):
            continue
        base = sqlite3.connect(f"file:{pathlib.Path(name).as_posix()}?mode=ro", uri=True)
        print(name, base.execute("SELECT friends_id_state, name FROM profile").fetchall())
        tables = [r[0] for r in base.execute("SELECT name FROM sqlite_master WHERE type='table'")]
        print({t: n for t in tables if (n := base.execute(f'SELECT count(*) FROM "{t}"').fetchone()[0])})
