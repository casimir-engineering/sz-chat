"""Loopback API for one app source. Only the caller may access the upstream app.

Persist the opaque ID returned by publish alongside the upstream room/message.
Before posting a reply, check that mapping and deduplicate reply_id durably,
or use reply_id as the upstream API's idempotency key. Never infer a room
from its title. One poller per source, with one reply outstanding at a time.
"""
from __future__ import annotations

from dataclasses import dataclass
import hashlib
import http.client
import json
import re
import secrets
import threading
import zlib

if __package__:
    from . import bridge
else:
    import bridge


@dataclass(frozen=True, repr=False)
class Reply:
    source: str
    thread_id: str
    event_id: str
    reply_id: str
    timestamp_ms: int
    text: str


class AppSource:
    def __init__(self, key: bytes, source: str, app_name: str, port: int = bridge.PORT):
        bridge.check(type(key) is bytes and len(key) == 32)
        bridge.check(type(port) is int and 1 <= port <= 65535)
        bridge.check(type(source) is str and bridge.SLUG.fullmatch(source))
        bridge.check(type(app_name) is str and 0 < len(app_name.strip()) <= len(app_name) <= 80)
        self._key, self._port = key, port
        self._source, self._name = source, app_name
        self._pending = None
        self._last, self._clock = 0, threading.Lock()
        self._receipts = {}

    def _tick(self):
        """Milliseconds now, never the same value twice: the order of corrections and records."""
        with self._clock:
            self._last = max(bridge.now(), self._last + 1)
            return self._last

    def publish(self, thread_id: str, event_id: str, *, thread: str, sender: str,
                text: str, can_reply: bool = False, message_timestamp_ms: int | None = None,
                from_me: bool = False, history: bool = False, group: bool = False,
                update: bool = False, reply_id: str | None = None) -> str:
        """Queue a message. Reuse its stable upstream IDs across retries.

        from_me: the account owner wrote it. history: import of an older message.
        group: the conversation has several people. update: the message with
        this event_id now reads like this. reply_id: this from_me message is
        the Reply with that ID, seen in the other app.
        BlockingIOError or another OSError means: not queued, try again.
        """
        bridge.check(type(thread_id) is str and bridge.SLUG.fullmatch(thread_id))
        bridge.check(type(event_id) is str and 0 < len(event_id) <= 4096 and event_id.strip())
        # Keep vendor message identifiers opaque and scoped to their room.
        eid = hashlib.sha256(bridge.encode([self._source, thread_id, event_id])).hexdigest()
        event = dict(source=self._source, app_name=self._name, thread_id=thread_id, event_id=eid,
                     thread=thread, sender=sender, text=text, can_reply=can_reply, timestamp_ms=bridge.now())
        # Absent means False, so only what applies travels.
        for flag, value in (("from_me", from_me), ("history", history), ("group", group), ("update", update)):
            bridge.check(type(value) is bool)
            if value:
                event[flag] = True
        if update:
            event["rev"] = self._tick()
        if reply_id is not None:
            event["reply_id"] = reply_id
        if message_timestamp_ms is not None:
            event["message_timestamp_ms"] = message_timestamp_ms
        bridge.post(self._port, self._key, bridge.validate(event, self._source))
        return eid

    def thread(self, thread_id: str, *, title: str, group: bool = False, can_reply: bool = False) -> str:
        """Announce a conversation, or its new title or can_reply. Returns the ID a reply may target.

        From then on this record, not its messages, decides title, group and
        can_reply. Repeating an unchanged record does nothing.
        """
        bridge.check(type(thread_id) is str and bridge.SLUG.fullmatch(thread_id))
        bridge.check(type(group) is bool and type(can_reply) is bool)
        eid = hashlib.sha256(bridge.encode([self._source, thread_id])).hexdigest()
        record = dict(kind="thread", source=self._source, app_name=self._name, thread_id=thread_id, event_id=eid,
                      thread=title, group=group, can_reply=can_reply, timestamp_ms=self._tick())
        bridge.post(self._port, self._key, bridge.validate(record, self._source))
        return eid

    def _exchange(self, path, fields):
        frame = bridge.seal(self._key, dict(fields, source=self._source, timestamp_ms=bridge.now()))
        conn = http.client.HTTPConnection(bridge.HOST, self._port, timeout=20)
        try:
            conn.request("POST", path, frame, {"Content-Type": "application/octet-stream"})
            response = conn.getresponse()
            if response.status == 204:
                return None
            bridge.check(path == "/v1/replies" and response.status == 200)
            headers = response.headers
            bridge.check(headers.get_content_type() == "application/octet-stream")
            bridge.check("Transfer-Encoding" not in headers and len(headers.get_all("Content-Length", [])) == 1)
            length = int(headers["Content-Length"])
            bridge.check(32 < length <= bridge.LIMIT)
            payload = response.read(length)
            bridge.check(len(payload) == length)
            try:
                return bridge.unpack(self._key, payload)
            except (bridge.InvalidTag, zlib.error, RecursionError, ValueError):
                raise ValueError("Invalid bridge response") from None
        finally:
            conn.close()

    def next_reply(self) -> Reply | None:
        """One authenticated long poll. None means no work is currently ready."""
        if self._pending is not None:
            raise RuntimeError("Finish the current reply before polling again")
        poll_id = secrets.token_hex(16)
        data = self._exchange("/v1/replies", {"poll_id": poll_id})
        if data is None:
            return None
        bridge.check(set(data) == {"source", "poll_id", "reply_id", "event_id", "thread_id", "text", "timestamp_ms"})
        bridge.check(data.pop("poll_id") == poll_id and data["source"] == self._source)
        bridge.check(type(data["reply_id"]) is str and re.fullmatch("[a-f0-9]{32}", data["reply_id"]))
        bridge.check(type(data["event_id"]) is str and re.fullmatch("[a-f0-9]{64}", data["event_id"]))
        now = bridge.now()
        ts = data["timestamp_ms"]
        bridge.check(type(ts) is int and now - bridge.REPLY_AGE < ts <= now + 30000)
        # Apply the bridge's identifier and text rules to the authenticated fields.
        bridge.validate(dict(source=self._source, thread_id=data["thread_id"], event_id=data["event_id"],
                             thread=self._name, sender=self._name, text=data["text"], timestamp_ms=ts), self._source)
        self._receipts = {rid: expiry for rid, expiry in self._receipts.items() if expiry > now}
        bridge.check(data["reply_id"] not in self._receipts)
        self._pending = Reply(**data)
        return self._pending

    def finish(self, reply: Reply, status: str) -> None:
        """Report a result. Retry this call after transport failure, never the app action."""
        bridge.check(reply is not None and reply is self._pending)
        bridge.check(status in ("submitted", "sent", "failed", "expired"))
        self._exchange("/v1/results", {"reply_id": reply.reply_id, "status": status})
        self._receipts[reply.reply_id] = reply.timestamp_ms + bridge.REPLY_AGE
        self._pending = None


class Refusal(Exception):
    """`error` says why: too_many_codes, too_many_devices, not_found or not_ready (try again)."""
    def __init__(self, status: int, error: str):
        super().__init__(error)
        self.status, self.error = status, error


class Codes:
    """Connection codes and connected devices of a running bridge.

    Whoever gets a code can read every conversation of the app. Only offer
    these calls to people who signed in, and only over a private connection.
    """
    def __init__(self, codes_key: str, host: str = bridge.HOST, port: int = bridge.PORT):
        """codes_key: what codes.key in the base folder holds."""
        bridge.check(type(codes_key) is str and re.fullmatch("[A-Za-z0-9_-]{43}", codes_key))
        self._key, self._host, self._port = codes_key, host, port

    def _call(self, method, path):
        conn = http.client.HTTPConnection(self._host, self._port, timeout=60)
        try:
            conn.request(method, path, headers={"Authorization": "Bearer " + self._key, "Content-Length": "0"})
            response = conn.getresponse()
            body = json.loads(response.read(1048576))
        finally:
            conn.close()
        if response.status != 200:
            raise Refusal(response.status, body.get("error", ""))
        return body

    def create(self) -> dict:
        """{id, link, svg, rows, expires_at_ms}. An unused earlier code stops working."""
        return self._call("POST", "/v1/codes")

    def code(self, code_id: str) -> dict:
        """{state, device?}: waiting, refused (someone had a wrong code; keep waiting), connected or expired."""
        return self._call("GET", f"/v1/codes/{code_id}")

    def devices(self) -> dict:
        """{devices: [{id, name, connected_at_ms, last_seen_ms}]}"""
        return self._call("GET", "/v1/devices")

    def remove(self, device_id: str) -> dict:
        """That device gets nothing more."""
        return self._call("DELETE", f"/v1/devices/{device_id}")
