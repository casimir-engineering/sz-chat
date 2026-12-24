#!/usr/bin/env python3
"""Connect one app to SZ Chat: shows a QR code to scan with SZ Chat, and remembers who scanned it."""
import argparse
import hmac
import html
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import secrets
import sqlite3
import sys
import threading
import time
import webbrowser

import base
import bridge
import friends_sink as sink
import hub
import qr
import source_api

PAGE = """<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width">
<title>Connect {name}</title><style>
body{{font:17px/1.45 system-ui,sans-serif;color:#1c1c1e;background:#f4f4f6;margin:0;min-height:100vh;display:grid;place-items:center}}
main{{text-align:center;padding:24px;max-width:420px}}svg{{width:min(320px,80vw);border-radius:16px;display:block;margin:24px auto}}
h1{{font-size:26px;margin:0 0 8px}}p{{margin:6px 0}}small{{color:#6b6b70}}
@media(prefers-color-scheme:dark){{body{{background:#1c1c1e;color:#f4f4f6}}small{{color:#a0a0a6}}}}</style>
<main><h1 id="t">Connect {name}</h1><p id="p">In SZ Chat on your phone, tap Scan QR code and point it here.
Your {name} conversations then appear in SZ Chat.</p><div id="q">{svg}<small>The code works once, for 10 minutes.</small></div></main>
<script nonce="{nonce}">
const show=(t,p)=>{{document.getElementById("t").textContent=t;document.getElementById("p").textContent=p;
document.getElementById("q").remove();clearInterval(timer)}};
const timer=setInterval(async()=>{{let s="closed";
try{{s=await(await fetch(location.pathname+"/state",{{cache:"no-store"}})).text()}}catch(e){{}}
if(s==="connected")show({connected},"You can close this page.");
else if(s!=="waiting"&&s!=="refused")show("This code no longer works","Run the command again for a new one.")}},1000);
</script></html>"""


class Page:
    """The code on this computer's own screen, at an address nobody can guess."""
    def __init__(self, name, svg):
        self.state, self.path, nonce = "waiting", "/" + secrets.token_urlsafe(24), secrets.token_urlsafe(16)
        shown = html.escape(name)
        connected = json.dumps(f"{name} is connected").replace("<", "\\u003c")
        body = PAGE.format(name=shown, svg=svg, nonce=nonce, connected=connected).encode()
        page = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def do_GET(self):
                local = self.headers.get_all("Host") == [f"127.0.0.1:{self.server.server_port}"]
                path = self.path.encode()
                if local and hmac.compare_digest(path, page.path.encode()):
                    self.answer(200, body, "text/html; charset=utf-8")
                elif local and hmac.compare_digest(path, page.path.encode() + b"/state"):
                    self.answer(200, page.state.encode(), "text/plain")
                else:
                    self.answer(404, b"", "text/plain")

            def answer(self, status, data, kind):
                self.send_response(status)
                for key, value in (("Content-Type", kind), ("Content-Length", str(len(data))),
                                   ("Cache-Control", "no-store"), ("Referrer-Policy", "no-referrer"),
                                   ("X-Content-Type-Options", "nosniff"),
                                   ("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; "
                                    f"script-src 'nonce-{nonce}'; connect-src 'self'; frame-ancestors 'none'")):
                    self.send_header(key, value)
                self.end_headers()
                self.wfile.write(data)

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        self.url = f"http://127.0.0.1:{self.server.server_port}{self.path}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def finish(self, state):
        self.state = state
        time.sleep(2.5)  # long enough for an open page to say so
        self.server.shutdown()


def show(args, codes, name):
    """Make a code, show it, and wait until someone scanned it."""
    try:
        code = codes.create()
    except hub.Refusal as refusal:
        raise base.Problem({
            "too_many_devices": "5 devices are connected already. Remove one first: connect.py --devices",
            "too_many_codes": "10 codes were made in the last hour. Try again later.",
        }.get(refusal.error, "SZ Chat's service cannot be reached. Check the Internet connection and try again.")) from None
    page = Page(name, code["svg"])
    print(qr.terminal(code["link"]))
    print(f"In SZ Chat, tap Scan QR code and scan this. It works once, for 10 minutes.\nLarger: {page.url}", flush=True)
    if args.print_link:
        print(code["link"], flush=True)
    if not args.no_open:
        webbrowser.open(page.url)
    end, state = time.monotonic() + args.seconds, "waiting"
    try:
        while state in ("waiting", "refused") and time.monotonic() < end:
            time.sleep(0.5)
            before, state = state, codes.code(code["id"])["state"]
            page.state = state
            if state == "refused" != before:
                print("Someone answered without the right code and was refused.", flush=True)
    except (hub.Refusal, OSError):
        state = "expired"
    page.finish("connected" if state == "connected" else "expired")
    if state != "connected":
        raise base.Problem("Nobody scanned the code in time. Run this again for a new one.")


def devices(args, codes):
    if args.remove:
        codes.remove(args.remove)
        print("Removed. It gets no new messages.")
        return
    found = codes.devices()["devices"]
    for device in found:
        when = time.strftime("%d %b %Y, %H:%M", time.localtime(device["last_seen_ms"] / 1000))
        print(f"{device['id']}  {device['name']}, last seen {when}")
    print("Remove one with: connect.py --remove ID" if found else "No device is connected.")


def main():
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", required=True, help="private folder for this app, for example ~/.sz-example")
    parser.add_argument("--source", help="the app's ID, for example my-chat")
    parser.add_argument("--name", help="the app's name as shown in SZ Chat")
    parser.add_argument("--helper", type=Path, default=base.HELPER, help="szchat-helper, if not in Applications")
    parser.add_argument("--no-open", action="store_true", help="do not open the page with the code")
    parser.add_argument("--devices", action="store_true", help="list the connected devices")
    parser.add_argument("--remove", metavar="ID", help="disconnect this device")
    parser.add_argument("--print-link", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--seconds", type=int, default=600, help=argparse.SUPPRESS)
    args = parser.parse_args()
    own = None
    try:
        folder = base.Base(args.base, create=True)
        about = folder.prepare(args.source, args.name)
        lock = folder.lock("run")
        if lock:  # nothing runs for this app: do it here
            sink.helper_mode(args.helper.expanduser().resolve())
            print("Preparing the code…", flush=True)
            store = hub.Store(folder.queue, bridge.read_key(folder.key), about["source"], about)
            codes = own = hub.Hub(folder, store, args.helper, deliver=False)
            own.thread.start()
        else:
            codes = source_api.Codes(folder.read_codes_key().decode(), about.get("host", bridge.HOST), about.get("port", bridge.PORT))
        if args.devices or args.remove:
            devices(args, codes)
        else:
            show(args, codes, about["name"])
            print(f"{about['name']} is connected." + (f" Messages arrive while this runs:\n"
                  f"  python3 -B run.py --base '{folder.path}'" if own else ""))
    except KeyboardInterrupt:
        sys.exit(130)
    except hub.Refusal as refusal:
        sys.exit("There is no such device." if refusal.status == 404 else "The bridge is busy. Try again.")
    except (base.Problem, sink.SinkError, OSError, ValueError, sqlite3.Error) as problem:
        if not own and isinstance(problem, (OSError, ValueError)):
            problem = "run.py does not answer. Stop it, start it again, then retry."
        sys.exit(f"Not connected. {problem}")
    finally:
        if own:
            own.close()


if __name__ == "__main__":
    main()
