"""Isolated source adapter checks, with actual HTTP on randomly assigned loopback ports."""
from dataclasses import replace
from pathlib import Path
import os
import tempfile
import threading
import unittest

if __package__:
    from . import bridge
    from .source_api import AppSource
else:
    import bridge
    from source_api import AppSource


class Responder(bridge.Ingress):
    """Local fixture for negative cases. Inspect the actual sealed poll."""
    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        fields = bridge.unpack(self.server.key, body)
        self.server.requests.append((self.path, fields))
        status, payload = self.server.answer(fields)
        self.send_response(status)
        self.send_header("Content-Length", str(len(payload)))
        self.send_header("Content-Type", "application/octet-stream")
        self.end_headers()
        self.wfile.write(payload)


class SourceTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.key = os.urandom(32)
        self.name = "example.chat"
        self.queue = bridge.Queue(Path(tmp.name) / "queue", self.key, self.name)
        self.addCleanup(self.queue.db.close)
        self.http = self.server(bridge.Ingress)
        self.api = self.client(self.http)

    def server(self, handler):
        http = bridge.HTTPServer((bridge.HOST, 0), handler)
        http.queue, http.ready = self.queue, threading.Event()
        http.key, http.requests = self.key, []
        self.addCleanup(http.server_close)
        worker = threading.Thread(target=http.serve_forever, args=(0.01,), daemon=True)
        worker.start()
        self.addCleanup(worker.join, 2)
        self.addCleanup(http.shutdown)
        return http

    def client(self, http):
        return AppSource(self.key, self.name, "Demo", http.server_port)

    def publish(self, room="room", **kwargs):
        return self.api.publish(room, "42:local", thread="Support", sender="Ada", text="Open today?", **kwargs)

    def reply(self, **changes):
        return dict(dict(source=self.name, event_id="e" * 64, reply_id="a" * 32, thread_id="room",
                         text="Yes, until 6.", timestamp_ms=bridge.now()), **changes)

    def test_thread_deduplication_and_historical_import(self):
        historical = bridge.now() - 365 * bridge.DAY
        eid = self.publish(message_timestamp_ms=historical, can_reply=True)
        self.assertEqual(eid, self.publish())
        other = self.publish("room-2")
        self.assertNotEqual(eid, other)
        posted = []
        self.assertEqual(self.queue.drain(posted.append), 2)
        self.assertEqual([row["event_id"] for row in posted], [eid, other])
        self.assertEqual(posted[0]["message_timestamp_ms"], historical)
        self.assertGreater(posted[0]["timestamp_ms"], historical)
        self.assertTrue(posted[0]["can_reply"])
        self.assertFalse(posted[1]["can_reply"])
        self.assertNotIn("message_timestamp_ms", posted[1])
        self.assertNotIn("42:local", str(posted))
        for timestamp in (True, 0, -1, bridge.now() + 600000):
            with self.assertRaises(ValueError):
                self.publish(message_timestamp_ms=timestamp)

    def test_round_trip(self):
        eid = self.publish(can_reply=True)
        for i, status in enumerate(("sent", "submitted", "expired", "failed")):
            item = self.reply(event_id=eid, reply_id=f"{i:032x}")
            self.assertTrue(self.queue.enqueue_reply(item))
            reply = self.api.next_reply()
            self.assertEqual(vars(reply), item)
            self.assertNotIn(reply.text, repr(reply))
            with self.assertRaises(RuntimeError):
                self.api.next_reply()
            with self.assertRaises(ValueError):
                self.api.finish(replace(reply, thread_id="another"), status)
            with self.assertRaises(ValueError):
                self.api.finish(reply, "delivered")
            self.api.finish(reply, status)
            self.assertEqual(self.queue.results(), [dict(item, status=status)])
            self.queue.finish(reply.reply_id)
            with self.assertRaises(ValueError):
                self.api.finish(reply, status)
            self.assertFalse(self.queue.enqueue_reply(item))

    def test_empty_and_invalid_app(self):
        self.queue.poll = lambda poll_id, **more: None
        self.assertIsNone(self.api.next_reply())
        for key, name in ((self.key, "another.app"), (os.urandom(32), self.name)):
            client = AppSource(key, name, "Demo", self.http.server_port)
            with self.assertRaises(ValueError):
                client.next_reply()
            with self.assertRaises(ValueError):
                client.publish("room", "1", thread="A", sender="A", text="Hello")

    def test_modified_or_misdirected_response(self):
        server = self.server(Responder)
        api = self.client(server)
        cases = [dict(source="wrong"), dict(poll_id="0"*32), dict(extra=True),
                 dict(event_id=None), dict(thread_id="../room"), dict(reply_id="invalid"),
                 dict(timestamp_ms=True), dict(timestamp_ms=bridge.now()-bridge.REPLY_AGE-10000),
                 dict(timestamp_ms=bridge.now()+60000), dict(text=" "), dict(text="a"*3001)]
        for changes in cases:
            with self.subTest(changes=list(changes)):
                server.answer = lambda req: (200, bridge.seal(self.key, dict(self.reply(poll_id=req["poll_id"]), **changes)))
                with self.assertRaises(ValueError):
                    api.next_reply()

        def modified(req):
            sealed = bridge.seal(self.key, self.reply(poll_id=req["poll_id"]))
            return 200, sealed[:-1] + bytes([sealed[-1] ^ 1])
        server.answer = modified
        with self.assertRaises(ValueError):
            api.next_reply()
        self.assertTrue(all(path == "/v1/replies" for path, _ in server.requests))

    def test_replayed_poll_and_duplicate_reply(self):
        server = self.server(Responder)
        api = self.client(server)
        frames = []
        def answer(req):
            frames.append(bridge.seal(self.key, self.reply(poll_id=req["poll_id"])))
            return 200, frames[-1]
        server.answer = answer
        reply = api.next_reply()
        server.answer = lambda _: (503, b"")
        with self.assertRaises(ValueError):
            api.finish(reply, "sent")
        server.answer = lambda _: (204, b"")
        api.finish(reply, "sent")
        server.answer = lambda _: (200, frames[0])
        with self.assertRaises(ValueError):
            api.next_reply()
        server.answer = answer
        with self.assertRaises(ValueError):
            api.next_reply()
        polls = [req["poll_id"] for path, req in server.requests if path == "/v1/replies"]
        self.assertEqual(len(set(polls)), 3)


if __name__ == "__main__":
    unittest.main()
