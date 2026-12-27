#!/usr/bin/env python3
"""The running bridge of one connected app: keeps its messages, sends them to every connected device, makes codes."""
import argparse
import base64
import hmac
from http.server import ThreadingHTTPServer
from ipaddress import ip_address
import json
import os
from pathlib import Path
import queue
import secrets
import signal
import sqlite3
import sys
import threading
import time
from urllib.parse import quote, urlencode
import zlib

import base
import bridge
from adding import PLAINLY
from bridge import now
import friends_sink as sink
import qr
from source_api import Refusal
from store import Store

LIFETIME = 600000          # a code
PAIR_WAIT = 60             # seconds for the pair message after we accepted a request
DEVICES_MAX, CODES_MAX = 5, 10
RELAY_WAIT = 12            # a helper that has just started finds its relay in this time
STRANGERS_MAX = 10         # requests answered in an hour while no code is shown
BATCH = 64
BYTES = 262144             # in one step to a device
LOOK = 0.1                 # seconds between two looks at whether the helper wrote something
MARK = "\nSZP2 "
FAILURES = (sink.SinkError, OSError, sqlite3.Error, ValueError, zlib.error, bridge.InvalidTag)


class Hub:
    """One thread owns the helper: pairing, delivery to each device and their replies take turns on it."""
    def __init__(self, folder, store, helper, deliver=True):
        store.sender = folder.sender  # where files from the devices arrive
        self.folder, self.store, self.helper, self.delivers = folder, store, helper.expanduser().resolve(), deliver
        self.about = folder.load()
        self.ready, self.stopping = threading.Event(), threading.Event()
        self.jobs = queue.Queue()
        self.codes, self.made, self.answered = {}, [], []
        self.waiting, self.leaving, self.blocked = {}, {}, {}
        self.mark = None       # the last message of the profile we looked at
        self.handled = set()   # pair messages, by their own ID: positions are used again after a deletion
        self.deaf = False      # the helper may ignore a second request from someone it heard
        self.given_out = {}    # files with the helper, and when we last asked about them
        self.restarted = self.looked = self.asked = self.polled = self.swept = self.reminded = -1e9
        self.written = None    # the version of the helper's database when we last looked
        self.news = False      # it wrote since the last turn: a device may have asked for something
        self.thread = threading.Thread(target=self.run, daemon=True)

    # From other threads: the four calls

    def _job(self, work, seconds=45):
        end = time.monotonic() + seconds
        while True:
            done = queue.Queue()
            self.jobs.put((work, done, end))
            self.ready.set()
            try:
                result = done.get(timeout=max(0.1, end - time.monotonic()))
            except queue.Empty:
                raise Refusal(503, 'not_ready') from None
            if not isinstance(result, Refusal):
                return result
            if result.status != 503 or time.monotonic() > end:
                raise result
            time.sleep(0.5)

    def create(self):
        return self._job(self._create)

    def code(self, code_id):
        code = self.codes.get(code_id)
        if not code:
            raise Refusal(404, 'not_found')
        state = code['state']
        if state in ('waiting', 'refused') and (now() >= code['expires'] or not code['live']):
            state = 'expired'
        return {'state': state, **({'device': code['device']} if code.get('device') else {})}

    def devices(self):
        return {'devices': [dict(id=d['id'], name=d['name'] or 'Phone', connected_at_ms=d['connected'],
                                 last_seen_ms=d['seen'] or d['connected']) for d in self.store.devices()]}

    def remove(self, device):
        return self._job(lambda: self._remove(device))

    # On the hub's own thread

    def run(self):
        delay = 1
        while not self.stopping.is_set():
            try:
                with sink.FriendsIpc(self.helper, self.folder.sender, sink.helper_mode(self.helper)) as self.ipc:
                    self.store.helper_knows(self.ipc.capabilities)
                    self.ipc.call('set_name', name=self.about['name'][:40])
                    self.db, self.given_out, self.noted, self.typed = None, {}, {}, {}
                    while not self.stopping.is_set():
                        try:
                            self.begin()
                            self.turn()
                            delay = 1
                        except sink.Gone:
                            raise
                        except FAILURES as problem:  # the same helper goes on
                            print(f'Delivery waits: {problem}', file=sys.stderr, flush=True)
                            self.db = None
                            self.stopping.wait(delay)
                            delay = min(delay * 2, 60)
            except FAILURES as problem:
                print(f'Delivery paused: {problem}', file=sys.stderr, flush=True)
                self.stopping.wait(delay)
                delay = min(delay * 2, 60)

    def read(self, sql, *args):
        """The profile's own database, which only its helper writes."""
        if not self.db:
            path = quote(str(self.ipc.state / 'friends.sqlite'))
            self.db = sqlite3.connect(f'file:{path}?mode=ro', uri=True, timeout=5)
        return self.db.execute(sql, args).fetchall()

    def wrote(self):
        """Whether the helper wrote to its database since the last look. Costs next to nothing."""
        version = self.read('PRAGMA data_version')[0][0]
        before, self.written = self.written, version
        return version != before

    def rest(self, seconds):
        """Until there is something to do: from the source, or from a device."""
        end = time.monotonic() + seconds
        while not self.ready.wait(max(0, min(LOOK, end - time.monotonic()))) and time.monotonic() < end:
            if self.wrote():
                self.news = True
                return

    def begin(self):
        if self.mark is None:
            mark = self.read('SELECT coalesce(max(seq),0) FROM messages')[0][0]
            # Someone accepted just before we stopped: their code went with us.
            known = {d['conversation'] for d in self.store.devices()}
            for conversation, in self.read('SELECT conversation_id FROM friends WHERE relation=2'):
                if conversation not in known:
                    self.waiting[conversation] = time.monotonic() + 5
            self.mark = mark

    def turn(self):
        self.ready.clear()
        while not self.jobs.empty():
            work, done, end = self.jobs.get()
            if time.monotonic() > end:
                continue  # nobody waits for it any more
            try:
                done.put(work())
            except Refusal as refusal:
                done.put(refusal)
        self.pair()
        busy = False
        if self.delivers:
            for device in self.store.devices():
                try:
                    if time.monotonic() >= self.blocked.get(device['id'], 0):
                        busy |= self.deliver(device)
                        self.replies(device)
                        self.note(device)
                        self.found(device)
                except sink.Rejected as problem:
                    # Only this device waits.
                    print(f"{device['name'] or 'A device'}: {problem}", file=sys.stderr, flush=True)
                    self.blocked[device['id']] = time.monotonic() + 60
            self.asked = time.monotonic() if self.asking() else self.asked
            self.results()
            self.files()
            self.news = False
            self.store.publish_echoes()
            self.store.end()
            self.store.tend_requests()
            if time.monotonic() - self.reminded > 15:
                self.reminded = time.monotonic()
                self.store.remind()
        if not busy:
            self.rest(0.4 if self.waiting or self.leaving or self.live() else 1)

    def deliver(self, device):
        found = self.store.next(device['id'], BATCH)
        batch, size = [], 0
        for seq, event in found:
            if event:
                batch.append(sink.full_event(event))
                size += len(bridge.encode(batch[-1]))
            if size > BYTES or (seq, event) == found[-1]:
                sink.send_events(self.ipc, device['conversation'], batch)
                self.store.sent(device['id'], seq)
                batch, size = [], 0
        return bool(found)

    def note(self, device):
        """Whether messages come in, to a device that is connected now. Nobody keeps it."""
        link = self.store.link_now()
        if link and 'chat.notes' in self.ipc.capabilities and self.noted.get(device['id']) != link:
            self.ipc.call('plugin_note', peer_id=device['conversation'], source=self.store.source, link=link)
            self.noted[device['id']] = link
        for said, about in list(self.store.typed) if self.store.types else ():
            if said > self.typed.get(device['id'], 0):
                self.typed[device['id']] = said
                if time.monotonic() - said < 10:
                    self.ipc.call('plugin_note', peer_id=device['conversation'], source=self.store.source, typing=about)

    def found(self, device):
        """What a search of this device found. It asks again until it has the answer."""
        found = self.store.answer_for(device['id'])
        if found:
            self.ipc.call('plugin_note', peer_id=device['conversation'], source=self.store.source, found=found)

    def asking(self):
        # Every second while the source waits for replies, or a device may want a picture.
        near = time.monotonic() - self.polled < 20 or any(d['level'] > 1 for d in self.store.devices())
        return self.news or time.monotonic() - self.asked >= (1 if near else 15)

    def replies(self, device):
        if not self.asking():
            return
        found = self.ipc.call('plugin_requests', peer_id=device['conversation'], source=self.store.source)
        level, can = found.get('level', 1), found.get('can', [])
        if type(can) is list and set(can) != device['can']:
            self.store.learned(device['id'], can)
        if type(level) is int and level != device['level']:
            self.store.understands(device['id'], level)
        if self.store.types:
            self.store.writes_here(device['id'], found.get('typing', []))
        for item in found.get('find', []) if self.store.adds else ():
            try:
                self.store.search(device['id'], item)
            except (ValueError, KeyError, TypeError):
                continue
        for item in found.get('replies', []):
            try:
                self.store.asked(item, device['id'])
            except (ValueError, KeyError, TypeError):
                continue  # not a request at all
            self.store.seen(device['conversation'])

    def results(self):
        devices = {d['id']: d['conversation'] for d in self.store.devices()}
        for item in self.store.results():
            asker = self.store.asked_by(item['reply_id'])
            conversation = devices.get(asker)
            if not asker and len(devices) == 1:
                conversation, = devices.values()  # a reply taken before devices had names
            if item.get('action') == 'add':
                item.setdefault('added', {'is': PLAINLY[item['status']]})
            item['thread_id'], item['event_id'] = item.get('was', (item['thread_id'], item['event_id']))
            if conversation:
                try:
                    sink.send_result(self.ipc, conversation, item)
                    if 'path' in item:
                        self.ipc.call('plugin_media_done', peer_id=conversation, reply_id=item['reply_id'])
                except sink.Rejected:
                    pass
            self.store.finish(item['reply_id'], item['status'])

    def files(self):
        """Gives the helper the files that devices asked for, and removes each once it is there."""
        news = self.news
        if time.monotonic() - self.swept > 600:
            self.swept = time.monotonic()
            self.store.sweep()
        moving = self.store.outgoing()
        devices = {d['id']: d['conversation'] for d in self.store.devices()} if moving else {}
        for item, path in moving:
            conversation, state = devices.get(self.store.asked_by(item['reply_id'])), 'failed'
            try:
                if conversation and path.is_file() and item['timestamp_ms'] > now() - bridge.REPLY_AGE:
                    about = dict(peer_id=conversation, reply_id=item['reply_id'])
                    if item['reply_id'] not in self.given_out:
                        self.ipc.call('plugin_media_send', source=self.store.source, media_id=item['media_id'],
                                      part=item['part'], path=str(path), **about)
                        self.given_out[item['reply_id']] = 0
                    if not news and time.monotonic() - self.given_out[item['reply_id']] < 1:
                        continue
                    self.given_out[item['reply_id']] = time.monotonic()
                    state = self.ipc.call('plugin_media_state', **about).get('state')
            except sink.Rejected as problem:
                print(f'A file could not be sent: {problem}', file=sys.stderr, flush=True)
            if state != 'sending':
                self.store.handed_over(item, state == 'done')
                self.given_out.pop(item['reply_id'], None)

    # Codes and pairing

    def live(self):
        return next((c for c in self.codes.values() if c['live'] and now() < c['expires']), None)

    def address(self):
        """Where this profile can be reached without the Friends host; {} from a helper that cannot say. Whoever asked
        within the hour is heard again: they are only trying a new code."""
        try:
            return self.ipc.call('plugin_source', again=True)
        except sink.Rejected:
            return {}

    def hear_again(self):
        """A helper ignores a second request from the same person for an hour. Here they are only trying a new code."""
        try:
            self.ipc.call('plugin_source', again=True)
        except sink.Rejected:
            if time.monotonic() - self.restarted < 3:
                return
            self.restarted, self.db = time.monotonic(), None
            self.ipc.restart()
        self.deaf = False

    def _create(self):
        self.made = [at for at in self.made if at > now() - 3600000]
        if len(self.made) >= CODES_MAX:
            raise Refusal(429, 'too_many_codes')
        if len(self.store.devices()) >= DEVICES_MAX:
            raise Refusal(409, 'too_many_devices')
        if self.deaf and not self.waiting and not self.leaving:
            self.hear_again()
        profile = self.ipc.snapshot('profile').get('id') or {}
        found = self.address()
        reserved = profile.get('state') in ('reserved', 'changed') or self.ipc.mode != 'online'
        if not profile.get('friends_id') or not (reserved or found.get('direct')):
            raise Refusal(503, 'not_ready')
        if (self.ipc.mode == 'online' and found.get('endpoint') and not found.get('relay')
                and time.monotonic() - self.ipc.opened < RELAY_WAIT):
            raise Refusal(503, 'not_ready')  # it knows its relay soon: without one, only the same network can answer
        key = self.read("SELECT value FROM meta WHERE key='identity_pk'")[0][0]
        fields = dict(v=1, id=profile['friends_id'], source=self.store.source, name=self.about['name'],
                      code=secrets.token_hex(16), key=base64.urlsafe_b64encode(bytes.fromhex(key)).decode().rstrip('='))
        if found.get('endpoint') and (found.get('relay') or found.get('direct')):
            fields['endpoint'] = found['endpoint']
            if found.get('relay') and len(found['relay']) <= 200:
                fields['relay'] = found['relay']
            if found.get('direct'):
                fields['direct'] = ','.join(found['direct'][:6])
        link = 'szchat://connect?' + urlencode(fields, quote_via=quote)
        for code in self.codes.values():
            code['live'] = False
        self.codes = {i: c for i, c in self.codes.items() if c['expires'] > now() - 3600000}
        code_id = secrets.token_hex(16)
        self.codes[code_id] = dict(code=fields['code'], expires=now() + LIFETIME, state='waiting', live=True)
        self.made.append(now())
        rows = [''.join('1' if dark else '0' for dark in row) for row in qr.matrix(link)]
        return dict(id=code_id, link=link, svg=qr.svg(link), rows=rows, expires_at_ms=self.codes[code_id]['expires'])

    def _remove(self, device):
        found = next((d for d in self.store.devices() if d['id'] == device), None)
        if not found:
            raise Refusal(404, 'not_found')
        self.store.forget_device(device)
        self.waiting.pop(found['conversation'], None)
        self.drop(found['conversation'])
        self.deaf = True
        return {}

    def drop(self, conversation):
        first = self.read('SELECT min(seq) FROM messages WHERE conversation_id=?', conversation)[0][0]
        if first is not None:
            self.mark = min(self.mark, first - 1)
        try:
            self.ipc.call('remove_friend', conversation_id=conversation, delete_history=True)
        except sink.Rejected:
            pass

    def pair(self):
        devices = {d['conversation'] for d in self.store.devices()}
        for conversation, in self.read('SELECT conversation_id FROM friends WHERE relation=0 AND left_list_at IS NULL'):
            self.answered = [at for at in self.answered if at > now() - 3600000]
            if not self.live():
                # Whoever scans an old code learns that it no longer works.
                if len(self.answered) >= STRANGERS_MAX:
                    break
                self.answered.append(now())
            self.ipc.call('accept_request', conversation_id=conversation)
            self.waiting[conversation], self.deaf = time.monotonic() + PAIR_WAIT, True
        for seq, item, conversation, body in self.read(
                "SELECT seq,item_id,conversation_id,CASE WHEN direction=0 AND instr(body,'\"kind\":\"pair\"')>0 THEN body END "
                "FROM messages WHERE seq>? ORDER BY seq LIMIT 500", self.mark):
            self.mark = seq
            given = self.given(body) if body and (conversation in self.waiting or conversation in devices) else None
            if given is None or item in self.handled:
                continue
            self.handled.add(item)
            self.waiting.pop(conversation, None)
            self.deaf = True
            code = self.live()
            if code and hmac.compare_digest(given.encode(), code['code'].encode()):
                self.connect(conversation, code)
            elif conversation not in devices:
                if code:
                    code['state'] = 'refused'
                self.refuse(conversation)
        for conversation, end in list(self.waiting.items()):
            if time.monotonic() > end:
                del self.waiting[conversation]
                self.refuse(conversation)
        for conversation, (message, end) in list(self.leaving.items()):
            state = self.read('SELECT state FROM outbox WHERE item_id=? AND conversation_id=?', message, conversation)
            if time.monotonic() > end or not state or state[0][0] in (3, 4):
                del self.leaving[conversation]
                if conversation not in devices:
                    self.drop(conversation)
        if self.deaf and not self.waiting and not self.leaving:
            self.hear_again()
        if time.monotonic() - self.looked > 30:
            self.looked = time.monotonic()
            for row in sink.contacts(self.ipc):
                if row.get('conversation_id') in devices and (row.get('route') or {}).get('kind') not in (
                        None, 'offline', 'connecting'):
                    self.store.seen(row['conversation_id'], row.get('title'))

    def given(self, body):
        """The code in a pair message for this app."""
        try:
            data = json.loads(body.rpartition(MARK)[2])
        except ValueError:
            return None
        if type(data) is dict and data.get('kind') == 'pair' and data.get('source') == self.store.source:
            return str(data.get('code'))
        return None

    def refuse(self, conversation):
        data = json.dumps({'kind': 'refused', 'source': self.store.source, 'timestamp_ms': now()}, separators=(',', ':'))
        try:
            sent = self.ipc.call('send_message', conversation_id=conversation, text='Not connected' + MARK + data,
                                 client_token=secrets.token_hex(16)).get('message_id')
        except sink.Rejected:
            sent = ''
        self.leaving[conversation] = (sent, time.monotonic() + (15 if sent else 0))

    def connect(self, conversation, code):
        name = self.read('SELECT name FROM friends WHERE conversation_id=?', conversation)[0][0]
        code.update(live=False, state='connected', device=self.store.connect(conversation, name or ''))
        self.leaving.pop(conversation, None)
        self.about.update(recipient=conversation, connected_at=now())
        self.folder.save(self.about)

    def close(self):
        self.stopping.set()
        self.ready.set()
        if self.thread.is_alive():
            self.thread.join(20)


class Handler(bridge.Ingress):
    def do_POST(self):
        if self.path == '/v1/codes':
            return self.answer()
        if self.path == '/v1/replies':
            self.server.hub.polled = time.monotonic()
        super().do_POST()

    def do_GET(self):
        self.answer()

    def do_DELETE(self):
        self.answer()

    def answer(self):
        """The four calls. Their key makes codes and manages devices, and does nothing else."""
        try:
            address, _, port = self.headers.get('Host', '').rpartition(':')
            ip_address(address.strip('[]'))  # a name could be a web page's, pointed at us
            bridge.check(int(port) == self.server.server_port and len(self.headers.get_all('Host')) == 1)
            bridge.check(not self.headers.get('Origin') and self.headers.get('Content-Length', '0') == '0')
        except ValueError:
            return self.reply(400, {'error': 'bad_request'})
        given = self.headers.get('Authorization', '').encode('latin-1')
        if not hmac.compare_digest(given, b'Bearer ' + self.server.codes_key):
            return self.reply(401, {'error': 'unauthorized'})
        try:
            self.reply(200, self.route(self.server.hub))
        except Refusal as refusal:
            self.reply(refusal.status, {'error': refusal.error})

    def route(self, hub):
        _, version, what, item, *rest = self.path.split('/', 4) + [''] * 3
        if version != 'v1' or any(rest):
            raise Refusal(404, 'not_found')
        call = (self.command, what)
        if call == ('POST', 'codes') and not item:
            return hub.create()
        if call == ('GET', 'codes') and item:
            return hub.code(item)
        if call == ('GET', 'devices') and not item:
            return hub.devices()
        if call == ('DELETE', 'devices') and item:
            return hub.remove(item)
        raise Refusal(404, 'not_found')

    def reply(self, status, body):
        data = json.dumps(body).encode()
        self.send_response(status)
        for name, value in (('Cache-Control', 'no-store'), ('Content-Type', 'application/json'),
                            ('X-Content-Type-Options', 'nosniff'), ('Content-Length', str(len(data)))):
            self.send_header(name, value)
        self.end_headers()
        self.wfile.write(data)


def main():
    os.umask(0o077)
    base.time_log()
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--base', required=True)
    parser.add_argument('--helper', type=Path, default=base.HELPER)
    parser.add_argument('--host', default=bridge.HOST)
    parser.add_argument('--port', type=int, default=bridge.PORT)
    args = parser.parse_args()

    def end(*_):
        raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, end)
    folder = base.Base(args.base)
    about = folder.load()
    store = Store(folder.queue, bridge.read_key(folder.key), about['source'], about)
    hub = Hub(folder, store, args.helper)
    with ThreadingHTTPServer((args.host, args.port), Handler) as server:
        server.daemon_threads = True
        server.queue, server.hub, server.ready = store, hub, hub.ready
        server.codes_key = folder.read_codes_key()
        hub.thread.start()
        try:
            server.serve_forever()
        finally:
            hub.close()


if __name__ == '__main__':
    try:
        main()
    except KeyboardInterrupt:
        pass
    except (base.Problem, *FAILURES) as problem:
        sys.exit(f'Bridge stopped. {problem}')
