import gzip
import os
from pathlib import Path
import tempfile
import sys
import time
import unittest
import threading
import bridge as b
import ux_review as ux


class TestBridge(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        root = Path(self.tmp.name)
        self.path = root / "queue"
        b.new_key(root / "key")
        self.key = b.read_key(root / "key")
        self.item = dict(source="ux-review", event_id="issue-1", thread_id="desktop", thread="Mac UI",
                         sender="UX review", text="Private UI request 👋", timestamp_ms=b.now())
        self.queue = b.Queue(self.path,self.key,"ux-review")
        self.addCleanup(self.queue.db.close)

    def test_push_queued_and_retried(self):
        with b.HTTPServer((b.HOST,0),b.Ingress) as http:
            http.queue, http.ready = self.queue, threading.Event()
            worker = threading.Thread(target=http.serve_forever)
            worker.start()
            try:
                for _ in range(2):
                    b.post(http.server_port, self.key, self.item)
                self.assertTrue(http.ready.is_set())
                with self.assertRaises(ValueError):
                    b.post(http.server_port, self.key, dict(self.item, source="another"))
                with self.assertRaises(ValueError):
                    b.post(http.server_port, os.urandom(32), self.item)
            finally:
                http.shutdown()
                worker.join()
        self.assertNotIn(b'Private UI', (self.path/'queue.sqlite').read_bytes())
        with self.assertRaises(OSError):
            self.queue.drain(lambda _: (_ for _ in ()).throw(OSError('offline')))
        reopened = b.Queue(self.path,self.key,'ux-review')
        self.addCleanup(reopened.db.close)
        out = []
        self.assertEqual(reopened.drain(out.append),1)
        self.assertEqual(out, [self.item])
        self.assertFalse(self.queue.push(b.seal(self.key,self.item)))
        self.assertEqual(self.queue.drain(out.append),0)
        self.assertIsNone(self.queue.db.execute('select frame from events').fetchone()[0])

    def test_persistent_sender_requires_exact_ack(self):
        frame = b.seal(self.key, self.item)
        self.queue.push(frame)
        bad = b.Sender([sys.executable,'-c',
            'import sys;sys.stdin.readline();print(\'{"accepted":true,"event_id":"other"}\',flush=True)', '--pipe'])
        try:
            with self.assertRaises(ValueError):
                self.queue.drain(bad)
        finally:
            bad.close()
        destination = self.path/"sink.py"
        destination.write_text("""import json,sys
for line in sys.stdin:
    item = json.loads(line)
    print(json.dumps(dict(event_id=item["event_id"],accepted=True)),flush=True)
""")
        with b.HTTPServer((b.HOST,0), b.Ingress) as server:
            server.queue = self.queue
            server.ready = threading.Event()
            server.stopping = threading.Event()
            worker = threading.Thread(target=b.pump,args=(server,[sys.executable,destination,'--pipe']),daemon=True)
            worker.start()
            try:
                for i in range(2):
                    if i:
                        self.queue.push(b.seal(self.key,dict(self.item,event_id="issue-2")))
                        server.ready.set()
                    deadline = time.monotonic()+4
                    while True:
                        with self.queue.lock:
                            if self.queue.db.execute("SELECT count(frame) FROM events").fetchone()[0] == 0:
                                break
                        self.assertLess(time.monotonic(),deadline)
                        time.sleep(0.02)
            finally:
                server.stopping.set()
                server.ready.set()
                worker.join(3)
                self.assertFalse(worker.is_alive())

    def test_room_local_ids_and_batched_import(self):
        events = [dict(self.item, thread_id=f"room{i}") for i in range(65)]
        for event in events:
            self.assertTrue(self.queue.push(b.seal(self.key, event)))
            self.assertFalse(self.queue.push(b.seal(self.key, event)))
        sent = []
        self.assertEqual(self.queue.drain(sent.append, limit=32), 32)
        self.assertEqual(self.queue.drain(sent.append, limit=32), 32)
        self.assertEqual(self.queue.drain(sent.append, limit=32), 1)
        self.assertEqual(sent, events)

    def test_return_queue_expiry_and_reopen(self):
        item = dict(source="ux-review", thread_id="desktop", event_id="issue-1",
                    reply_id="a"*32, timestamp_ms=b.now()-b.REPLY_AGE-1000, text="Private reply")
        self.assertTrue(self.queue.enqueue_reply(item))
        self.assertFalse(self.queue.enqueue_reply(item))
        self.assertIsNone(self.queue.poll("a"*32, seconds=0))
        self.assertEqual(self.queue.results(), [dict(item, status="expired")])
        self.queue.finish(item["reply_id"])
        item.update(reply_id="b"*32, timestamp_ms=b.now())
        self.assertTrue(self.queue.enqueue_reply(item))
        with self.assertRaises(ValueError):
            self.queue.complete(item["reply_id"], "submitted")
        self.assertNotIn(b'Private reply', (self.path/'queue.sqlite').read_bytes())
        reopened = b.Queue(self.path,self.key,"ux-review")
        self.addCleanup(reopened.db.close)
        self.assertEqual(reopened.poll("b"*32, seconds=0), dict(item, poll_id="b"*32))
        self.assertIsNone(self.queue.poll("c"*32, seconds=0))
        reopened.complete(item["reply_id"], "sent")
        self.assertEqual(self.queue.results(), [dict(item, status="sent")])
        self.queue.finish(item["reply_id"])
        self.assertFalse(reopened.enqueue_reply(item))
        self.assertEqual(reopened.results(), [])

    def test_integrity_and_compression(self):
        event = dict(self.item, text='A'*3000)
        frame = b.seal(self.key,event)
        self.assertLess(len(frame), 512)
        self.assertNotEqual(frame,b.seal(self.key,event))
        self.assertEqual(b.unseal(self.key,frame,'ux-review'),event)
        for i in (0,4,20,len(frame)-1):
            bad = bytearray(frame)
            bad[i] ^= 1
            with self.assertRaises((b.InvalidTag, ValueError)):
                self.queue.push(bytes(bad))

    def test_scope_and_fields(self):
        for changes in [dict(source='other'),dict(destination='someone'),dict(text=''),dict(text='a'*3001),
                        dict(thread_id='../abc'), dict(timestamp_ms=0), dict(sender='a\nb'),dict(thread='\u202eui')]:
            with self.assertRaises(ValueError):
                self.queue.push(b.seal(self.key, dict(self.item,**changes)))
        with self.assertRaises(ValueError):
            b.Queue(self.path,self.key,'different')

    def test_bounded_decompression_and_no_extra_frames(self):
        for invalid in (gzip.compress(b' '*100000),gzip.compress(b.encode(self.item))+gzip.compress(b'{}')):
            nonce = os.urandom(12)
            frame = b.VERSION+nonce+b.AESGCM(self.key).encrypt(nonce,invalid,b.VERSION)
            with self.assertRaises(ValueError):
                self.queue.push(frame)


class TestReviewer(unittest.TestCase):
    def test_model_cannot_select_recipient(self):
        image = bytes.fromhex("89504e470d0a1a0a")
        self.assertTrue(ux.body(image, "test/vision")["provider"]["zdr"])
        issue = {"priority":"P1","request":"Move the overlapping buttons apart."}
        result = ux.events({"issues":[issue,issue]}, "Mac", image)
        self.assertEqual(len(result),1)
        self.assertEqual(result[0]["source"], "ux-review")
        self.assertEqual(result[0]["thread"], "Mac UI")
        self.assertEqual(result[0]["event_id"], ux.events({"issues":[issue]}, "Mac", image)[0]["event_id"])
        for patch in [dict(destination="other"),dict(priority="admin"),dict(request="")]:
            with self.assertRaises(ValueError):
                ux.events({"issues":[dict(issue,**patch)]}, "Mac", image)


if __name__ == '__main__':
    unittest.main()
