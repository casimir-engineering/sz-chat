#!/usr/bin/env python3
"""Local push ingress for one opt-in source. Never accept caller-supplied destinations."""
import argparse
import base64
import gzip
import hashlib
import hmac
import http.client
import json
import os
import re
import select
import sqlite3
import stat
import subprocess
import sys
import threading
import time
import unicodedata
import zlib
from http.server import BaseHTTPRequestHandler, HTTPServer, ThreadingHTTPServer
from pathlib import Path

from cryptography.hazmat.primitives.ciphers.aead import AESGCM
from cryptography.exceptions import InvalidTag

VERSION = b"SZP1"
HOST, PORT, PATH = '127.0.0.1', 38473, '/v1/events'
LIMIT = 32768
DAY = 86400000
SLUG = re.compile(r'[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}')
FIELDS = {'source','event_id','thread_id','thread','sender','text','timestamp_ms'}


def now():
    return time.time_ns() // 1000000


def check(ok):
    if not ok:
        raise ValueError('Invalid event or configuration')


def validate(event, source, *, queued=False):
    check(type(event) is dict and FIELDS <= set(event) <= FIELDS | {'can_reply','app_name','message_timestamp_ms'} and event['source'] == source)
    for field in ('source','event_id','thread_id'):
        check(type(event[field]) is str and SLUG.fullmatch(event[field]))
    check(type(event['timestamp_ms']) is int and (queued or now()-7*DAY <= event['timestamp_ms'] <= now()+300000))
    if 'message_timestamp_ms' in event:
        check(type(event['message_timestamp_ms']) is int and 0 < event['message_timestamp_ms'] <= now()+300000)
    check(type(event.get('can_reply',False)) is bool)
    if 'app_name' in event:
        check(type(event['app_name']) is str and 0<len(event['app_name'].strip())<=80)
    for field in ('thread','sender','text') + (('app_name',) if 'app_name' in event else ()):
        text = event[field]
        check(type(text) is str and text.strip() and len(text) <= (3000 if field == 'text' else 120))
        check(not any(unicodedata.category(c) in ('Cc','Cs','Zl','Zp') and
                      not (field == 'text' and c in '\n\r\t') or
                      c in '\u202a\u202b\u202c\u202d\u202e\u2066\u2067\u2068\u2069' for c in text))
    return event


def encode(event):
    return json.dumps(event, separators=(',',':'), ensure_ascii=False, sort_keys=True).encode()


def seal(key, event):
    nonce = os.urandom(12)
    return VERSION + nonce + AESGCM(key).encrypt(nonce, gzip.compress(encode(event), compresslevel=1, mtime=0), VERSION)


def unique(items):
    result = dict(items)
    check(len(result) == len(items))
    return result


def unpack(key, frame):
    check(32 < len(frame) <= LIMIT and frame[:4] == VERSION)
    compressed = AESGCM(key).decrypt(frame[4:16], frame[16:], VERSION)
    unpack = zlib.decompressobj(16 + zlib.MAX_WBITS)
    raw = unpack.decompress(compressed, LIMIT+1)
    check(len(raw) <= LIMIT and unpack.eof and not unpack.unused_data)
    item = json.loads(raw.decode('utf8'), object_pairs_hook=unique)
    check(type(item) is dict)
    return item


def unseal(key, frame, source, *, queued=False):
    return validate(unpack(key,frame),source,queued=queued)


def new_key(path):
    with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), 'wb') as key:
        key.write(base64.urlsafe_b64encode(os.urandom(32)).rstrip(b'=') + b'\n')


def read_key(path):
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK),'rb') as key:
        st = os.fstat(key.fileno())
        check(stat.S_ISREG(st.st_mode) and st.st_uid == os.getuid() and not st.st_mode & 0o077)
        data = key.read(45).strip()
        check(re.fullmatch(rb'[A-Za-z0-9_-]{43}',data))
        return base64.urlsafe_b64decode(data+b'=')


class Queue:
    """Only the original sealed frame and keyed receipts go to disk."""
    def __init__(self, folder, key, source):
        folder.mkdir(mode=0o700, exist_ok=True)
        st = folder.lstat()
        check(stat.S_ISDIR(st.st_mode) and st.st_uid == os.getuid() and not st.st_mode & 0o077)
        self.key, self.source = key, source
        check(SLUG.fullmatch(source))
        self.db = sqlite3.connect(folder/'queue.sqlite', check_same_thread=False)
        self.lock = threading.Lock()
        self.delivery = threading.Lock()
        self.available = threading.Condition(self.lock)
        self.polls = {}
        with self.db:
            self.db.execute("CREATE TABLE IF NOT EXISTS replies(id BLOB PRIMARY KEY, created INTEGER, frame BLOB, state TEXT, lease INTEGER)")
            self.db.execute("CREATE INDEX IF NOT EXISTS replies_state ON replies(state,lease)")
            self.db.execute('CREATE TABLE IF NOT EXISTS events (id BLOB PRIMARY KEY, created INTEGER, frame BLOB)')
            self.db.execute('CREATE INDEX IF NOT EXISTS events_expiry ON events (created) WHERE frame IS NULL')
            self.db.execute('CREATE INDEX IF NOT EXISTS events_pending ON events(created) WHERE frame IS NOT NULL')
            self.db.execute('CREATE TABLE IF NOT EXISTS config (binding BLOB PRIMARY KEY)')
            binding = self.tag(b'source', source)
            self.db.execute('INSERT INTO config SELECT ? WHERE NOT EXISTS (SELECT 1 FROM config)',(binding,))
            check(self.db.execute('SELECT binding FROM config').fetchall() == [(binding,)])

    def tag(self, purpose, value):
        return hmac.digest(self.key, purpose + b'\0' + value.encode(), 'sha256')

    def event_tag(self, event):
        return self.tag(b'event2', '\0'.join(event[k] for k in ('source','thread_id','event_id')))

    def push(self, frame):
        event = unseal(self.key, frame, self.source)
        eid = self.event_tag(event)
        with self.lock, self.db:
            self.db.execute('DELETE FROM events WHERE frame IS NULL AND created < ?', (now()-8*DAY,))
            if self.db.execute('SELECT 1 FROM events WHERE id=?',(eid,)).fetchone():
                return False
            pending, total = self.db.execute('SELECT count(frame), count(*) FROM events').fetchone()
            if pending >= 4096 or total >= 100000:
                raise BufferError()
            self.db.execute('INSERT INTO events VALUES (?,?,?)', (eid, now(), frame))
        return True

    def enqueue_reply(self, item):
        check(set(item) == {"source","reply_id","event_id","thread_id","timestamp_ms","text"})
        check(item["source"] == self.source and type(item["timestamp_ms"]) is int)
        check(re.fullmatch("[0-9a-f]{32}",item["reply_id"]))
        check(SLUG.fullmatch(item["event_id"]) and SLUG.fullmatch(item["thread_id"]))
        check(type(item["text"]) is str and 0 < len(item["text"]) <= 3000)
        tag = self.tag(b'reply', item["reply_id"])
        expired = not now()-300000 < item["timestamp_ms"] <= now()+30000
        with self.available, self.db:
            self.db.execute("DELETE FROM replies WHERE state='done' AND created<?",(now()-8*DAY,))
            if self.db.execute("SELECT 1 FROM replies WHERE id=?",(tag,)).fetchone():
                return False
            self.db.execute("INSERT INTO replies VALUES(?,?,?,?,?)",
                (tag,now(),seal(self.key,item),'expired' if expired else 'pending',0))
            self.available.notify_all()
            return True

    def _reply(self, tag, data):
        obj = unpack(self.key, data)
        check(obj["source"] == self.source and self.tag(b'reply', obj["reply_id"]) == tag)
        return obj

    def poll(self, poll_id, seconds=14):
        end = time.monotonic()+seconds
        with self.available:
            self.polls = {tag:ts for tag,ts in self.polls.items() if ts>time.monotonic()-610}
            check(poll_id not in self.polls and len(self.polls) < 4096)
            self.polls[poll_id] = time.monotonic()
            while True:
                with self.db:
                    row = self.db.execute("SELECT id,frame FROM replies WHERE state='pending' AND lease<=? ORDER BY rowid LIMIT 1",(now(),)).fetchone()
                    if row:
                        tag, data = row
                        item = self._reply(tag,data)
                        if item["timestamp_ms"] <= now()-300000:
                            self.db.execute("UPDATE replies SET state='expired' WHERE id=?",(tag,))
                            continue
                        self.db.execute("UPDATE replies SET lease=? WHERE id=?",(now()+30000,tag))
                        return dict(item, poll_id=poll_id)
                remaining = end-time.monotonic()
                if remaining <= 0:
                    return None
                self.available.wait(remaining)

    def complete(self, reply_id, status):
        check(status in ('submitted','expired','failed','sent'))
        tag = self.tag(b'reply',reply_id)
        with self.lock, self.db:
            row = self.db.execute("SELECT state,lease FROM replies WHERE id=?", (tag,)).fetchone()
            check(row and row[0] in ('pending','done',status) and row[1] > 0)
            self.db.execute("UPDATE replies SET state=? WHERE id=? AND state='pending'",(status,tag))

    def results(self):
        with self.lock, self.db:
            self.db.execute("UPDATE replies SET state='expired' WHERE state='pending' AND created<=?", (now()-300000,))
            return [dict(self._reply(tag, data),status=status) for tag,data,status in self.db.execute(
                "SELECT id,frame,state FROM replies WHERE state NOT IN ('pending','done') ORDER BY rowid LIMIT 32")]

    def finish(self, reply_id):
        with self.lock, self.db:
            self.db.execute("UPDATE replies SET state='done', frame=NULL WHERE id=? AND state NOT IN ('pending','done')",
                            (self.tag(b'reply',reply_id),))

    def drain(self, send, limit=None):
        count = 0
        with self.delivery:
            while limit is None or count < limit:
                with self.lock:
                    row = self.db.execute('SELECT id, frame FROM events WHERE frame IS NOT NULL ORDER BY created, rowid LIMIT 1').fetchone()
                if not row:
                    return count
                eid, frame = row
                item = unseal(self.key, frame, self.source, queued=True)
                check(eid in (self.event_tag(item), self.tag(b'event', item['event_id'])))
                send(item)
                with self.lock, self.db:
                    self.db.execute('UPDATE events SET frame=NULL WHERE id=?', (eid,))
                count += 1
        return count


class Ingress(BaseHTTPRequestHandler):
    def setup(self):
        super().setup()
        self.connection.settimeout(4)

    def log_message(self, *args):
        pass

    def do_POST(self):
        response = b""
        try:
            check(self.path in (PATH,"/v1/replies","/v1/results") and self.headers.get_content_type() == 'application/octet-stream')
            check('Transfer-Encoding' not in self.headers and len(self.headers.get_all('Content-Length', [])) == 1)
            size = int(self.headers['Content-Length'])
            check(32 < size <= LIMIT)
            payload = self.rfile.read(size)
            check(len(payload) == size)
            q = self.server.queue
            if self.path == PATH:
                if q.push(payload):
                    self.server.ready.set()
            else:
                data = unpack(q.key, payload)
                check(data.get("source") == q.source and type(data.get("timestamp_ms")) is int
                      and abs(data["timestamp_ms"]-now()) < 300000)
                if self.path == "/v1/replies":
                    check(set(data)=={"source","poll_id","timestamp_ms"} and re.fullmatch("[0-9a-f]{32}", data["poll_id"]))
                    self.server.last_poll = time.monotonic()
                    self.server.ready.set()
                    item = q.poll(data["poll_id"])
                    if item:
                        response = seal(q.key,item)
                else:
                    check(set(data)=={"source","reply_id","timestamp_ms","status"} and re.fullmatch("[0-9a-f]{32}", data["reply_id"]))
                    q.complete(data["reply_id"],data["status"])
                    self.server.ready.set()
            status = 200 if response else 204
        except BufferError:
            status = 503
        except (ValueError, TypeError, InvalidTag, zlib.error, RecursionError):
            status = 400
        except (sqlite3.Error, OSError):
            status = 503
        self.send_response(status)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(response)))
        self.send_header("Content-Type","application/octet-stream")
        self.end_headers()
        if response:
            self.wfile.write(response)


def deliver(command, event):
    subprocess.run(command, input=encode(event)+b'\n', stdout=subprocess.DEVNULL,
                   stderr=subprocess.DEVNULL, check=True, timeout=90)


class Sender:
    """One local-only pipe. Acknowledge each input before advancing the queue."""
    def __init__(self, command, diagnostics=False):
        self.command = command
        self.child = None
        if '--pipe' in command:
            self.child = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                          stderr=None if diagnostics else subprocess.DEVNULL, bufsize=0)

    def __call__(self, event):
        if not self.child:
            return deliver(self.command, event)
        response = self.exchange(event)
        check(type(response) is dict and response.get("accepted") is True and
              response.get("event_id") == event["event_id"])

    def exchange(self, event):
        stream = self.child
        deadline = time.monotonic() + 45
        data = memoryview(encode(event)+b'\n')
        os.set_blocking(stream.stdin.fileno(), False)
        while data:
            if not select.select([], [stream.stdin], [], max(0, deadline - time.monotonic()))[1]:
                raise TimeoutError()
            size = os.write(stream.stdin.fileno(), data)
            data = data[size:]
        reply = bytearray()
        while not reply.endswith(b'\n'):
            if not select.select([stream.stdout], [], [], max(0, deadline - time.monotonic()))[0]:
                raise TimeoutError()
            chunk = os.read(stream.stdout.fileno(), 4096)
            check(chunk and len(reply)+len(chunk) <= 1048576)
            reply.extend(chunk)
        return json.loads(reply, object_pairs_hook=unique)

    def sync_replies(self, queue):
        for result in queue.results():
            ack = self.exchange({"op":"result","item":result})
            check(ack.get("accepted") is True and ack.get("reply_id")==result["reply_id"])
            queue.finish(result["reply_id"])
        batch = self.exchange({"op":"requests","source":queue.source})
        check(type(batch) is dict and type(batch.get("replies")) is list)
        for item in batch["replies"]:
            queue.enqueue_reply(item)

    def close(self):
        if self.child:
            self.child.stdin.close()
            try:
                self.child.wait(12)
            except subprocess.TimeoutExpired:
                self.child.terminate()
                self.child.wait(5)
            self.child.stdout.close()


def pump(server, command):
    delay = 1
    while not server.stopping.is_set():
        sender = None
        try:
            sender = Sender(command)
            while not server.stopping.is_set():
                server.ready.clear()
                # Service live reply requests between batches of an archive import.
                duplex = bool(sender.child and '--replies' in command)
                drained = server.queue.drain(sender, limit=32 if duplex else None)
                delay = 1
                if duplex:
                    sender.sync_replies(server.queue)
                    if drained == 32:
                        continue
                    active = time.monotonic() - getattr(server, "last_poll", -60) < 20
                    server.ready.wait(1 if active else 15)
                elif sender.child:
                    while not server.ready.wait(10) and not server.stopping.is_set():
                        if sender.child.poll() is not None:
                            raise OSError()
                else:
                    server.ready.wait()
        except (subprocess.SubprocessError, OSError, sqlite3.Error, InvalidTag, ValueError, zlib.error):
            print("Delivery paused. Check the paired sender and queue.", file=sys.stderr)
            server.stopping.wait(delay)
            delay = min(delay*2, 300)
        finally:
            if sender:
                sender.close()


def post(port, key, event):
    conn = http.client.HTTPConnection(HOST, port, timeout=10)
    try:
        conn.request("POST", PATH, seal(key,event), {"Content-Type":"application/octet-stream"})
        check(conn.getresponse().status == 204)
    finally:
        conn.close()


def main():
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("init","serve","post","pending","drain"))
    parser.add_argument("--key", type=Path, required=True)
    parser.add_argument("--source")
    parser.add_argument("--state", type=Path)
    parser.add_argument("--port", type=int, default=PORT)
    parser.add_argument("--sink", nargs=argparse.REMAINDER, help="Trusted local command and arguments, last option")
    args = parser.parse_args()
    if args.mode == "init":
        return new_key(args.key)
    key = read_key(args.key)
    if not args.source:
        parser.error("Select one source")
    if args.mode == "post":
        for line in sys.stdin.buffer:
            check(len(line) <= LIMIT)
            post(args.port, key, validate(json.loads(line, object_pairs_hook=unique), args.source))
        return
    if not args.state:
        parser.error("Specify a private state directory")
    q = Queue(args.state, key, args.source)
    if args.mode == "pending":
        print(q.db.execute('SELECT count(frame) FROM events').fetchone()[0])
        return
    if args.mode == "drain":
        check(args.sink)
        sender = Sender(args.sink)
        try:
            print(q.drain(sender))
        finally:
            sender.close()
        return
    with ThreadingHTTPServer((HOST,args.port),Ingress) as server:
        server.queue = q
        server.ready = threading.Event()
        server.stopping = threading.Event()
        worker = None
        if args.sink:
            worker = threading.Thread(target=pump,args=(server,args.sink),daemon=True)
            worker.start()
        try:
            server.serve_forever()
        finally:
            server.stopping.set()
            server.ready.set()
            if worker:
                worker.join(60)


if __name__ == '__main__':
    try:
        main()
    except KeyboardInterrupt:
        pass
    except (OSError, ValueError, TypeError, sqlite3.Error, InvalidTag, zlib.error, RecursionError, subprocess.SubprocessError):
        sys.exit("Bridge stopped. Check configuration, input and local sender.")
