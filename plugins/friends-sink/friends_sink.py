#!/usr/bin/env python3
"""Send one structured event to one explicitly configured Friends conversation."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import socket
import stat
import subprocess
import sys
import time
from typing import Any

MARKER = ".friends-sink-profile"
APP_ID = "app.shenzhen.szchat"
MAX_LINE = 65536
FLAGS = ("can_reply", "from_me", "history", "group", "update")
RICH = ("origin", "sender_id", "media", "coming", "card", "quote", "mentions", "mentions_me", "notice", "edited", "recalled", "removed",
        "features", "picture", "member_count", "person", "reaction_choices", "partial", "expires", "expires_s", "forget", "translation")
MAX_MESSAGE = 32768
RECHECK_SECONDS = 60
START_SECONDS = 45
ANSWER_SECONDS = 60       # a busy computer answers late; the helper still has its work
SLUG = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,127}\Z")


class SinkError(RuntimeError):
    pass


class Rejected(SinkError):
    """Friends answered, and said no."""


class Slow(SinkError):
    """No answer yet from a helper that is there. The answer, when it comes, is skipped."""


class Gone(SinkError):
    """The helper ended, or nothing at all comes from it: only a new one helps."""


def private_dir(path: Path, create: bool = False) -> None:
    if create:
        path.mkdir(mode=0o700, parents=True, exist_ok=True)
    try:
        info = path.lstat()
    except OSError as exc:
        raise SinkError("profile directory is unavailable") from exc
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.geteuid() or stat.S_IMODE(info.st_mode) & 0o077:
        raise SinkError("profile directory must be owned by this user and mode 0700")


def init_profile(path_arg: str) -> Path:
    path = Path(path_arg).expanduser().absolute()
    if path.is_symlink():
        raise SinkError("profile path may not be a symlink")
    if path.exists():
        private_dir(path)
        marker = path / MARKER
        if marker.is_symlink():
            raise SinkError("profile marker may not be a symlink")
        if not marker.is_file():
            if any(path.iterdir()):
                raise SinkError("refusing to mark a non-empty directory as a new sink profile")
            marker.write_text("friends-sink dedicated profile v1\n", encoding="ascii")
            marker.chmod(0o600)
    else:
        path.mkdir(mode=0o700, parents=True)
        path.chmod(0o700)
        marker = path / MARKER
        marker.write_text("friends-sink dedicated profile v1\n", encoding="ascii")
        marker.chmod(0o600)
    private_dir(path)
    if not (path / MARKER).is_file():
        raise SinkError("dedicated profile marker is missing")
    return path


def check_profile(path_arg: str) -> Path:
    path = Path(path_arg).expanduser().absolute()
    if path.is_symlink():
        raise SinkError("profile path may not be a symlink")
    private_dir(path)
    marker = path / MARKER
    if not marker.is_file() or marker.is_symlink():
        raise SinkError("run init-profile first to create a dedicated profile")
    if stat.S_IMODE(marker.stat().st_mode) != 0o600 or marker.stat().st_uid != os.geteuid():
        raise SinkError("dedicated profile marker has unsafe ownership or permissions")
    return path


def state_path(profile: Path, mode: str) -> Path:
    suffix = "SZChat/Friends" if mode == "online" else "SZChat-Local/Friends"
    return profile / suffix


def sanitized_env(profile: Path, helper_state: Path) -> dict[str, str]:
    env = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": str(profile)}
    for key in ("LANG", "LC_ALL", "TMPDIR"):
        if os.environ.get(key):
            env[key] = os.environ[key]
    env["CFFIXED_USER_HOME"] = str(profile)
    env["XDG_DATA_HOME"] = str(profile / ".local/share")
    env["XDG_CONFIG_HOME"] = str(profile / ".config")
    env["XDG_STATE_HOME"] = str(profile / ".local/state")
    env["SZFRIENDS_STATE_DIR"] = str(helper_state)
    return env


class FriendsIpc:
    def __init__(self, helper: Path, profile: Path, mode: str):
        if os.name != "posix":
            raise SinkError("friends-sink requires a Unix domain socket")
        if not helper.is_file() or not os.access(helper, os.X_OK):
            raise SinkError("helper binary is not executable")
        self.helper, self.profile, self.mode = helper, profile, mode
        state = state_path(profile, mode)
        if mode == "local-only":
            network = state / "qa-network"
            private_dir(state, create=True)
            private_dir(network)
        self.state = state
        sock_path = state / "ipc/helper.sock"
        if len(os.fsencode(sock_path)) >= 104:
            raise SinkError("profile path is too long for the Friends local socket; choose a shorter profile path")
        env = sanitized_env(profile, state)
        self.process = subprocess.Popen([str(helper)], stdin=subprocess.DEVNULL,
                                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                        env=env, close_fds=True)
        self.socket = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.socket.settimeout(10)
        self.opened = time.monotonic()
        self.buffer = bytearray()
        self.counter = self.received = 0
        self.checked: dict[str, float] = {}
        self.snapshots: dict[str, dict[str, Any]] = {}
        deadline = time.monotonic() + START_SECONDS
        try:
            while True:
                if self.process.poll() is not None:
                    raise SinkError("Friends helper did not start")
                try:
                    self.socket.connect(str(sock_path))
                    break
                except (FileNotFoundError, ConnectionRefusedError):
                    if time.monotonic() >= deadline:
                        raise SinkError("timed out starting the local Friends helper")
                    time.sleep(0.03)
            self.send({
                "type": "hello", "id": "0",
                "protocol": {"major": 1, "minor": 0, "min_major": 1},
                "client": {"app_id": APP_ID, "app_name": "Friends Sink", "app_version": "1.0",
                           "toolkit": "python", "reveal_in": "Files", "pid": os.getpid()},
                "embedded_helper": None,
                "capabilities": ["drop.files", "files.private", "groups", "nearby.requests"], "open_formats": [], "locale": "en",
            })
            welcome = self.read_frame(deadline)
            if welcome.get("type") != "welcome":
                raise SinkError("Friends helper rejected the local handshake")
            self.capabilities = welcome.get("capabilities", [])
            self.call("activate")
        except Exception:
            self.close()
            raise

    def send(self, frame: dict[str, Any]) -> None:
        data = json.dumps(frame, ensure_ascii=False, separators=(",", ":")).encode("utf-8") + b"\n"
        self.socket.settimeout(ANSWER_SECONDS)
        try:
            self.socket.sendall(data)
        except OSError as exc:
            raise Gone("local Friends helper takes nothing any more") from exc

    def read_frame(self, deadline: float) -> dict[str, Any]:
        while True:
            newline = self.buffer.find(b"\n")
            if newline >= 0:
                line = bytes(self.buffer[:newline])
                del self.buffer[:newline + 1]
                try:
                    frame = json.loads(line)
                except (UnicodeDecodeError, json.JSONDecodeError) as exc:
                    raise Gone("invalid frame from local Friends helper") from exc
                if frame.get("type") == "snapshot":
                    self.snapshots[str(frame.get("subscription", ""))] = frame.get("data", {})
                return frame
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise Slow("timed out waiting for local Friends helper")
            self.socket.settimeout(remaining)
            try:
                chunk = self.socket.recv(65536)
            except socket.timeout:
                continue
            except OSError as exc:
                raise Gone("local Friends helper disconnected") from exc
            if not chunk:
                raise Gone("local Friends helper disconnected")
            self.received += len(chunk)
            self.buffer.extend(chunk)
            if len(self.buffer) > 8 * 1024 * 1024:
                raise Gone("local Friends helper frame exceeded the limit")

    def wait(self, what: str, found: Any) -> dict[str, Any]:
        """The first frame that is `found`. Answers to requests nobody waits for any more pass by."""
        deadline, before = time.monotonic() + ANSWER_SECONDS, self.received
        try:
            while not found(frame := self.read_frame(deadline)):
                pass
            return frame
        except Slow as exc:
            if self.received == before:
                raise Gone(f"nothing came from the local Friends helper for {ANSWER_SECONDS} s") from exc
            raise Slow(f"no answer to {what} yet") from exc

    def call(self, command: str, **fields: Any) -> dict[str, Any]:
        self.counter += 1
        request_id = f"sink-{self.counter}"
        self.send({**fields, "type": command, "id": request_id})
        frame = self.wait(command, lambda frame: frame.get("re") == request_id)
        if not frame.get("ok"):
            error = frame.get("error") or {}
            raise Rejected(f"Friends rejected {command} ({error.get('code', 'error')})")
        result = frame.get("result")
        return result if isinstance(result, dict) else {}

    def snapshot(self, view: str) -> dict[str, Any]:
        sub = self.call("subscribe", view=view, params={}).get("subscription")
        if not isinstance(sub, str) or not sub:
            raise SinkError("Friends did not open the requested local view")
        if sub not in self.snapshots:
            self.wait(view, lambda _: sub in self.snapshots)
        # Do not keep old directory snapshots or leave a subscription
        # generating updates while a streaming source is idle.
        self.call("unsubscribe", subscription=sub)
        return self.snapshots.pop(sub)

    def restart(self) -> None:
        self.close()
        self.__init__(self.helper, self.profile, self.mode)

    def close(self) -> None:
        try:
            self.socket.close()
        except OSError:
            pass
        process = getattr(self, "process", None)
        if process and process.poll() is None:
            # Allow the private helper to flush durable state on last disconnect.
            try:
                process.wait(timeout=2)
            except subprocess.TimeoutExpired:
                process.terminate()
                try:
                    process.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=2)

    def __enter__(self) -> "FriendsIpc":
        return self

    def __exit__(self, *_: object) -> None:
        self.close()


def contacts(ipc: FriendsIpc) -> list[dict[str, Any]]:
    data = ipc.snapshot("list")
    return [row for row in data.get("rows", []) if isinstance(row, dict)]


def active_contact(rows: list[dict[str, Any]], conversation_id: str) -> dict[str, Any]:
    for row in rows:
        if row.get("conversation_id") != conversation_id:
            continue
        waiting = row.get("waiting") if isinstance(row.get("waiting"), dict) else {}
        if row.get("blocked") or row.get("request_direction") or waiting.get("kind") == "request":
            raise SinkError("configured recipient is not an accepted direct friend")
        if not row.get("drop_label"):
            raise SinkError("configured recipient is not available as a direct chat")
        return row
    raise SinkError("configured recipient was not found in the dedicated profile")


def safe_text(value: Any, name: str, maximum: int, allow_newlines: bool = False) -> str:
    if not isinstance(value, str) or not value or len(value) > maximum:
        raise SinkError(f"invalid {name}")
    for char in value:
        if ord(char) < 32 and not (allow_newlines and char in "\n\r\t"):
            raise SinkError(f"invalid {name}")
        if 0x7f <= ord(char) < 0xa0 or 0x202a <= ord(char) <= 0x202e or 0x2066 <= ord(char) <= 0x2069:
            raise SinkError(f"invalid {name}")
    return value


def validate_event(event: Any) -> dict[str, Any]:
    if not isinstance(event, dict):
        raise SinkError("event must be a JSON object")
    record = "kind" in event
    required = {"source", "event_id", "thread_id", "thread", "timestamp_ms"} | ({"kind"} if record else {"sender", "text"})
    optional = {"app_name", "group", "can_reply"} if record else {"app_name", "message_timestamp_ms", "rev", "reply_id", *FLAGS}
    if not required <= set(event) <= required | optional or event.get("kind", "thread") != "thread":
        raise SinkError("event must contain exactly the documented fields")
    for key in ("source", "event_id", "thread_id"):
        value = event[key]
        if not isinstance(value, str) or not SLUG.fullmatch(value):
            raise SinkError(f"invalid {key}")
    thread = safe_text(event["thread"], "thread", 120)
    timestamp = event.get("message_timestamp_ms", event["timestamp_ms"])
    if isinstance(timestamp, bool) or not isinstance(timestamp, int) or not (0 <= timestamp <= 253402300799999):
        raise SinkError("invalid timestamp_ms")
    if any(type(event.get(flag, False)) is not bool for flag in FLAGS):
        raise SinkError("invalid event flag")
    if ("rev" in event) != event.get("update", False) or type(event.get("rev", 0)) is not int:
        raise SinkError("invalid rev")
    if "reply_id" in event and not (event.get("from_me") and isinstance(event["reply_id"], str)
                                    and re.fullmatch("[0-9a-f]{32}", event["reply_id"])):
        raise SinkError("invalid reply_id")
    name = safe_text(event.get("app_name", event["source"][:80]), "app_name", 80)
    clean = {"source": event["source"], "event_id": event["event_id"], "thread_id": event["thread_id"],
             "app_name": name, "can_reply": event.get("can_reply",False),
             "thread": thread, "timestamp_ms": timestamp}
    if record:
        return dict(clean, kind="thread", group=event.get("group", False))
    clean["sender"] = safe_text(event["sender"], "sender", 120)
    clean["text"] = safe_text(event["text"], "text", 3000, allow_newlines=True)
    clean.update((flag, True) for flag in FLAGS[1:] if event.get(flag))
    clean.update((key, event[key]) for key in ("rev", "reply_id") if key in event)
    return clean


def plain(event: Any) -> Any:
    """What an event says in text alone."""
    return {key: value for key, value in event.items() if key not in RICH} if isinstance(event, dict) else event


def full_event(event: dict[str, Any]) -> dict[str, Any]:
    """For the hub, which checked every field: the same event with photos, mentions and the rest."""
    if event.get("kind") == "needs_you":
        # Inside a record of the app: devices that know nothing of it take that silently.
        inner = {key: event[key] for key in ("rev", "done", "title", "text", "text_desktop", "open", "thread_id", "since_ms", "reminder")
                 if key in event}
        return {"kind": "app", **{key: event[key] for key in ("source", "event_id", "timestamp_ms", "app_name", "rev", "alert") if key in event},
                "needs_you": {"id": event["event_id"], **inner}}
    if event.get("kind") == "contact_request":  # so, too
        inner = {key: event[key] for key in ("rev", "name", "picture", "state", "contact", "thread_id") if key in event}
        return {"kind": "app", **{key: event[key] for key in ("source", "event_id", "timestamp_ms", "app_name", "rev", "alert") if key in event},
                "contact_request": {"id": event["event_id"], **inner}}
    if event.get("kind", "thread") != "thread":
        return event
    clean = {**validate_event(plain(event)), **{key: event[key] for key in RICH if key in event and key != "origin"}}
    shown = "media" if "media" in clean else "card"
    shorter = [lambda: clean[shown].pop("preview", None) and clean[shown].update(has_preview=True),
               lambda: clean.pop("mentions", None), lambda: clean.get("quote", {}).pop("text", None),
               lambda: clean.pop("translation", None)]
    if shown in clean:
        clean[shown] = dict(clean[shown])
    else:
        shorter.pop(0)
    while shorter and len(readable_message(clean).encode()) > MAX_MESSAGE:
        shorter.pop(0)()
    return clean


def readable_message(event: dict[str, Any]) -> str:
    meta = {"kind": "event", **event}
    if meta["kind"] != "event":
        visible = meta.get("thread") or meta.get("app_name") or "Update"
    else:
        visible = f"{meta['thread']} · {meta['sender']}\n{meta.pop('text')}"
        # What a person wrote is never taken for the line that this one ends with.
        visible = visible.replace("\nSZP2 {", "\nSZP2  {")
    data = json.dumps(meta,ensure_ascii=False,separators=(",",":"))
    if meta["kind"] == "event":
        # Libraries take `"kind":"app"` anywhere for the record of an app, which is silent. This is a mini app's card.
        data = data.replace('"kind":"app"', '"kind": "app"')
    return visible + "\nSZP2 " + data


def dispatch(ipc, recipient, raw, replies):
    command = json.loads(raw)
    if not replies or type(command) is not dict or "op" not in command:
        return do_once(ipc, recipient, raw, replies)
    if command["op"] == "requests":
        return ipc.call("plugin_requests",peer_id=recipient,source=command["source"])
    if command["op"] != "result":
        raise SinkError("Unexpected bridge action")
    return send_result(ipc, recipient, command["item"])


def send_result(ipc: FriendsIpc, recipient: str, item: dict[str, Any]) -> dict[str, Any]:
    status = item["status"]
    if status not in ("failed","expired","submitted","sent","gone"):
        raise SinkError("Unsupported result")
    meta = {key:item[key] for key in ("source","thread_id","event_id","reply_id")}
    meta.update(kind="result",status=status,timestamp_ms=int(time.time()*1000))
    if "added" in item:
        meta["add"] = item["added"]
    message = f"Reply · {status}\n\nSZP2 " + json.dumps(meta,separators=(",",":"))
    ipc.call("send_message",conversation_id=recipient,text=message,
             client_token=idempotency_token(recipient, meta["source"], "result/"+meta["reply_id"]+("/"+status if item.get("later") else "")))
    return {"accepted":True, "reply_id":meta["reply_id"]}


def idempotency_token(recipient: str, source: str, event_id: str) -> str:
    raw = f"friends-sink\0{recipient}\0{source}\0{event_id}".encode("ascii")
    return hashlib.sha256(raw).hexdigest()[:32]


def event_key(event: dict[str, Any]) -> str:
    if event.get("kind", "thread") != "thread":
        return f"{event['kind']}/{event.get('thread_id', '')}/{event['event_id']}/{event.get('rev', event['timestamp_ms'])}"
    # Every correction and every version of a conversation record is its own message.
    if event.get("kind") == "thread":
        return f"thread/{event['thread_id']}/{event['timestamp_ms']}"
    key = f"event/{event['thread_id']}/{event['event_id']}"
    return f"{key}/{event['rev']}" if "rev" in event else key


def do_once(ipc: FriendsIpc, recipient: str, line: bytes, replies: bool=False) -> dict[str, Any]:
    if not re.fullmatch(r"[A-Za-z0-9._-]{1,128}", recipient):
        raise SinkError("recipient must be an explicit direct conversation ID")
    try:
        event = validate_event(plain(json.loads(line.decode("utf-8"))))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise SinkError("stdin must contain one UTF-8 JSON event line") from exc
    # The helper itself refuses to send to anyone but an accepted friend. This
    # reads the whole contact list, so not for every event.
    if time.monotonic() - ipc.checked.get(recipient, -RECHECK_SECONDS) >= RECHECK_SECONDS:
        active_contact(contacts(ipc), recipient)
        ipc.checked[recipient] = time.monotonic()
    event["can_reply"] = event["can_reply"] and replies
    return send_event(ipc, recipient, event)


def send_event(ipc: FriendsIpc, recipient: str, event: dict[str, Any]) -> dict[str, Any]:
    text = readable_message(event)
    if len(text.encode()) > MAX_MESSAGE:
        raise SinkError("formatted event exceeds the supported message length")
    ipc.call("send_message", conversation_id=recipient, text=text,
             client_token=idempotency_token(recipient, event["source"], event_key(event)))
    return {"accepted": True, "event_id": event["event_id"]}


def send_events(ipc: FriendsIpc, recipient: str, events: list[dict[str, Any]]) -> None:
    """Many at once where the helper can, for an import. The same event never goes out twice.
    forget: our own profile keeps nothing of it once the device has it."""
    forget = [event.pop("forget", False) for event in events]
    if (len(events) > 1 or any(forget)) and getattr(ipc, "bulk", True):
        items = [{"text": readable_message(event), "client_token":
                  idempotency_token(recipient, event["source"], event_key(event)),
                  **({"forget": True} if gone else {})} for event, gone in zip(events, forget)]
        try:
            ipc.call("plugin_send", peer_id=recipient, items=items)
            ipc.bulk = True
            return
        except Rejected:
            if getattr(ipc, "bulk", False):
                raise
            ipc.bulk = False  # a helper from before this call
    for event in events:
        send_event(ipc, recipient, event)


identified: dict[tuple[str, int, int], str] = {}


def helper_mode(helper: Path) -> str:
    """Asked once for each helper file."""
    if not helper.is_file() or not os.access(helper, os.X_OK):
        raise SinkError("helper binary is not executable")
    info = helper.stat()
    file = (str(helper), info.st_size, info.st_mtime_ns)
    if file in identified:
        return identified[file]
    try:
        version = subprocess.check_output([str(helper), "--version"], text=True, stderr=subprocess.DEVNULL,
                                          timeout=30).strip().split()
    except (OSError, subprocess.SubprocessError) as exc:
        raise SinkError("could not identify the SZ Chat helper") from exc
    if not version or version[0] != "szchat-helper" or version[-1] not in ("online", "local-only"):
        raise SinkError("expected the bundled szchat-helper executable")
    identified[file] = version[-1]
    return version[-1]


def cli() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--helper", type=Path, help="path to the normal szchat-helper executable")
    parser.add_argument("--profile", help="dedicated friends-sink profile directory")
    parser.add_argument("--recipient", help="one explicit accepted Friends conversation ID")
    parser.add_argument("--once", action="store_true", help="read one JSON event line and send it")
    parser.add_argument("--set-name", help="set the visible display name of the dedicated sender")
    parser.add_argument("--show-id", action="store_true", help="print the dedicated profile Friends ID")
    parser.add_argument("--pair-to", metavar="FRIENDS_ID", help="request a direct pairing with this Friends ID")
    parser.add_argument("--requests", action="store_true", help="list incoming friend requests in this profile")
    parser.add_argument("--accept-request", metavar="CONVERSATION_ID", help="accept this exact incoming request")
    parser.add_argument("--contacts", action="store_true", help="list contacts and IDs in this profile")
    parser.add_argument("--replies", action="store_true", help="enable reply exchange with the configured source")
    parser.add_argument("--pipe", action="store_true", help="send newline JSON events until stdin closes")
    parser.add_argument("--settle-seconds", type=float, default=3.0,
                        help="keep the private helper alive this long after the last accepted event (default: 3)")
    parser.add_argument("--init-profile", action="store_true", help="create an empty private dedicated profile")
    args = parser.parse_args()
    try:
        if args.init_profile:
            if not args.profile or any((args.once, args.pipe, args.set_name, args.show_id, args.pair_to, args.requests, args.accept_request, args.contacts)):
                raise SinkError("init-profile needs only --profile")
            path = init_profile(args.profile)
            print(json.dumps({"profile": str(path), "initialized": True}))
            return 0
        if not all((args.helper, args.profile)):
            raise SinkError("--helper and --profile are required")
        if args.settle_seconds < 0 or args.settle_seconds > 30:
            raise SinkError("settle-seconds must be between 0 and 30")
        modes = sum(bool(x) for x in (args.once, args.pipe, args.set_name, args.show_id, args.pair_to, args.requests, args.accept_request, args.contacts))
        if modes != 1:
            raise SinkError("choose exactly one mode")
        profile = check_profile(args.profile)
        helper = args.helper.expanduser().resolve()
        mode = helper_mode(helper)
        with FriendsIpc(helper, profile, mode) as ipc:
            if args.once:
                if not args.recipient:
                    raise SinkError("--once requires an explicit --recipient")
                line = sys.stdin.buffer.readline(MAX_LINE + 1)
                if not line or len(line) > MAX_LINE or not line.endswith(b"\n"):
                    raise SinkError("stdin must provide one JSON line no larger than 64 KiB")
                result = dispatch(ipc, args.recipient, line[:-1], args.replies and args.pipe)
                print(json.dumps(result, separators=(",", ":")), flush=True)
                time.sleep(args.settle_seconds)
            elif args.pipe:
                if not args.recipient:
                    raise SinkError("--pipe requires an explicit --recipient")
                accepted = 0
                while True:
                    line = sys.stdin.buffer.readline(MAX_LINE + 1)
                    if not line:
                        break
                    if len(line) > MAX_LINE or not line.endswith(b"\n"):
                        raise SinkError("each event must be one JSON line no larger than 64 KiB")
                    result = dispatch(ipc, args.recipient, line[:-1], args.replies and args.pipe)
                    print(json.dumps(result, separators=(",", ":")), flush=True)
                    accepted += 1
                if accepted:
                    time.sleep(args.settle_seconds)
            elif args.set_name:
                name = safe_text(args.set_name.strip(), "name", 40)
                ipc.call("set_name", name=name)
                print(json.dumps({"name": name}))
            elif args.show_id:
                data = ipc.snapshot("list")
                friends_id = (data.get("footer") or {}).get("friends_id")
                if not isinstance(friends_id, str) or not friends_id:
                    raise SinkError("dedicated profile has no Friends ID yet")
                print(json.dumps({"friends_id": friends_id}))
            elif args.pair_to:
                result = ipc.call("add_by_id", friends_id=args.pair_to)
                print(json.dumps({"request_sent": True, "message": result.get("message", "")}, ensure_ascii=False))
                time.sleep(args.settle_seconds)
            elif args.requests:
                rows = contacts(ipc)
                pending = [row for row in rows if row.get("request_direction") == "incoming"
                           or (isinstance(row.get("waiting"), dict) and row["waiting"].get("kind") == "request")]
                print(json.dumps([{"conversation_id": r.get("conversation_id"), "title": r.get("title", "")}
                                  for r in pending], ensure_ascii=False))
            elif args.accept_request:
                row = next((r for r in contacts(ipc) if r.get("conversation_id") == args.accept_request), None)
                if not row or row.get("request_direction") != "incoming" or row.get("blocked"):
                    raise SinkError("that ID is not an incoming request in this profile")
                ipc.call("accept_request", conversation_id=args.accept_request)
                print(json.dumps({"accepted": True, "conversation_id": args.accept_request}))
                time.sleep(args.settle_seconds)
            elif args.contacts:
                print(json.dumps([{"conversation_id": r.get("conversation_id"), "title": r.get("title", ""),
                                   "request_direction": r.get("request_direction", ""), "blocked": bool(r.get("blocked"))}
                                  for r in contacts(ipc)], ensure_ascii=False))
        return 0
    except (SinkError, OSError, ValueError) as exc:
        print(f"friends-sink: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(cli())
