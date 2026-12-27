"""Adding a contact in the app (PROTOCOL.md, **Adding a contact**): one search, and one request to who was found. What the
person typed and who was found are only in memory. Of a request the bridge keeps, sealed, to whom it went."""
import json
import secrets
import time

import bridge
from bridge import check, now

# What became of a request, and the status that an earlier library takes for it.
ENDS = {'sent': 'sent', 'added': 'sent', 'contact': 'gone', 'later': 'failed', 'needs_you': 'failed', 'changed': 'failed',
        'refused': 'gone', 'waiting': 'gone', 'expired': 'expired', 'unsure': 'submitted'}
PLAINLY = {'sent': 'sent', 'gone': 'refused', 'failed': 'unsure', 'submitted': 'unsure', 'expired': 'expired'}  # a result without `add`
ANSWERS = ('person', 'none', 'later', 'needs_you', 'refused', 'failed')
SEARCH, KNOWN = 60, 600    # seconds: that a device waits for an answer, and that somebody who was found can be asked
MONTH = 30 * bridge.DAY    # after so long without a word a request has run out
NOTE = 1024                # bytes that a device takes of the moment
SOURCE = len('{"source":"","found":}')


def size(value):
    return len(json.dumps(value, ensure_ascii=False, separators=(',', ':')).encode())


def cut(text, most):
    """At most so many bytes, ending with a whole character."""
    if len(text.encode()) <= most:
        return text
    text = text.encode()[:most - 3].decode(errors='ignore').rstrip()
    while text and (text[-1] in '\u200d\ufe0f' or '\U0001f1e6' <= text[-1] <= '\U0001f1ff'):
        text = text[:-1]
    return text + '…'


class Adding:
    """The part of the store that adds contacts."""

    def begin_adding(self):
        self.adds = False                                      # until our helper says that it passes this on
        self.searches, self.answers, self.found = {}, {}, {}   # by device, by device, by `found_id`
        self.begun = {}   # every search of the last minutes: none goes to the app twice, also when two of a person's devices ask in turn
        self.db.execute('CREATE TABLE IF NOT EXISTS added(id BLOB PRIMARY KEY, who BLOB, state TEXT, at INTEGER, frame BLOB)')
        for tag, in self.db.execute("SELECT id FROM added WHERE state='asked'").fetchall():
            self._over(tag, 'expired')  # whom it was for is forgotten

    def _offers(self):
        row = self.db.execute('SELECT frame FROM log WHERE message=? AND record IS NOT NULL', (self.tag(b'app', '\0icon'),)).fetchone()
        return self.adds and row and self._open(row[0]).get('add_contact') or {}

    def _say_adds(self):
        """Our helper passes it on now: the devices hear that the app can."""
        if not self.adds:
            self.db.execute("DELETE FROM told WHERE what='adds'")
        elif self.db.execute("INSERT OR IGNORE INTO told VALUES ('adds')").rowcount:
            row = self.db.execute('SELECT seq,frame FROM log WHERE message=? AND record IS NOT NULL', (self.tag(b'app', '\0icon'),)).fetchone()
            event = row and self._open(row[1])
            if event and 'add_contact' in event:
                self.db.execute('DELETE FROM log WHERE seq=?', (row[0],))
                event['timestamp_ms'] = self._tick()
                self._take(event, self.event_tag(event))

    # Searches

    def search(self, device, item):
        """A device looks for somebody. It says so again until it has the answer."""
        bridge.shape(item, {'id', 'by', 'value'}, {'country'})
        bridge.token(item['id'])
        with self.available:
            if self.searches.get(device, {}).get('id') == item['id']:
                return
            last = self.answers.get(device, {})
            if last.get('id') == item['id']:
                last['given'] = False
                return
            self.begun = {i: at for i, at in self.begun.items() if at > time.monotonic() - 2 * SEARCH}
            if item['id'] in self.begun:
                return
            if item['by'] not in self._offers().get('by', ()):
                self.answers[device] = dict(id=item['id'], given=False, note={'id': item['id'], 'is': 'refused'})
                return
            bridge.line(item['value'], 64)
            check((item['by'] == 'phone') == ('country' in item))
            check('country' not in item or type(item['country']) is str and item['country'].isascii() and item['country'].isdigit() and len(item['country']) <= 3)
            self.begun[item['id']] = time.monotonic()
            self.searches[device] = dict(item, key=secrets.token_hex(16), until=time.monotonic() + SEARCH, session=None)
            self.available.notify_all()

    def next_search(self, session):
        for one in self.searches.values():
            if one['session'] is None and one['until'] > time.monotonic():
                one['session'] = session or ''
                return dict(action='find', source=self.source, reply_id=one['key'], thread_id=bridge.CONTACTS, event_id='', text=one['value'],
                            by=one['by'], timestamp_ms=now(), **({'country': one['country']} if 'country' in one else {}))

    def answer(self, reply_id, **said):
        """What the app says to a search. One that nobody waits for any more is no mistake."""
        bridge.shape(said, {'is'}, {'person', 'until_ms', 'words'})
        check(said['is'] in ANSWERS and (said['is'] == 'person') == ('person' in said))
        person = said.get('person')
        if 'until_ms' in said:
            bridge.number(said['until_ms'], 1, now() + 366 * bridge.DAY)
        if 'words' in said:
            bridge.line(said['words'], 500)
        if person:
            bridge.shape(person, {'id', 'name'}, {'line', 'picture', 'contact', 'chat', 'me', 'message'})
            bridge.slug(person['id'])
            bridge.line(person['name'], 200)
            if 'line' in person:
                bridge.line(person['line'], 200)
            if 'picture' in person:
                bridge.token(person['picture'])
            if person.get('contact', True) is not True:
                bridge.slug(person['contact'])
            if 'chat' in person:
                bridge.slug(person['chat'])
            check(all(person.get(flag, True) is True for flag in ('me', 'message')))
        with self.lock:
            device = next((device for device, one in self.searches.items() if one['key'] == reply_id), None)
            if device:
                self._answer(device, said)

    def _answer(self, device, said):
        one, person = self.searches.pop(device), dict(said.get('person', {}))
        note = {'id': one['id'], 'is': said['is']}
        if 'until_ms' in said:
            note['until_in_ms'] = max(0, said['until_ms'] - now())
        if 'words' in said:
            note['words'] = cut(said['words'], 240)
        if person:
            found, own = secrets.token_hex(16), person.pop('id')
            before = self.db.execute("SELECT state FROM added WHERE who=? AND state IN ('given','waiting','unsure') ORDER BY state='unsure',at DESC",
                                     (self.tag(b'who', own),)).fetchone()
            self.found = {i: known for i, known in self.found.items() if known['until'] > time.monotonic()}
            self.found[found] = dict(device=device, own=own, name=person['name'], picture=person.get('picture'), seen=now(),
                                     until=time.monotonic() + KNOWN)
            person.update(found_id=found, name=cut(person['name'], 192), **({'line': cut(person['line'], 120)} if 'line' in person else {}),
                          **({'request': 'unsure' if before[0] == 'unsure' else 'waiting'} if before else {}))
            note['person'] = person
            for key in ('chat', 'line', 'picture'):
                if SOURCE + len(self.source) + size(note) > NOTE:
                    person.pop(key, None)
        self.answers[device] = dict(id=one['id'], given=False, note=note)

    def answer_for(self, device):
        with self.lock:
            last = self.answers.get(device)
            if last and not last['given']:
                last['given'] = True
                return last['note']

    # Requests. Each goes to the app once: whether it was handed over is written in the same step.

    def _look_up_add(self, item, device):
        known, offers = self.found.get(item['event_id'], {}), self._offers()
        tag = self.tag(b'reply', item['reply_id'])
        fresh = known.get('device') == device and known['until'] > time.monotonic() and bool(offers)
        for key, most in (('text', offers.get('greeting', 0)), ('remark', offers.get('remark', 0))):
            fresh = fresh and len(item.get(key, '')) <= most
            if item.get(key):
                bridge.line(item[key], 200)
        if not fresh:
            return item, 'expired'
        del self.found[item['event_id']]
        item['message_id'] = known['own']
        frame = dict(reply_id=item['reply_id'], device=device, name=known['name'], seen=known['seen'], item={k: v for k, v in item.items() if k not in ('text', 'remark')},
                     **({'picture': known['picture']} if known['picture'] else {}))
        self.db.execute('INSERT OR REPLACE INTO added VALUES (?,?,?,?,?)', (tag, self.tag(b'who', known['own']), 'asked', now(), bridge.seal(self.key, frame)))
        return item, 'pending'

    def _added(self, tag):
        row = self.db.execute('SELECT state,frame FROM added WHERE id=?', (tag,)).fetchone()
        return (row[0], bridge.unpack(self.key, row[1])) if row else (None, {})

    def hand_over(self, tag, item):
        """Before the app gets it. True: it does not, because another one to the same person is on its way."""
        if item.get('action') != 'add':
            return False
        state, frame = self._added(tag)
        if state != 'asked':
            self._over(tag, 'expired')
            return True
        # One of unclear end that this person was told of before they asked holds nothing up.
        if self.db.execute("SELECT 1 FROM added WHERE who=? AND id<>? AND (state IN ('given','waiting') OR state='unsure' AND at>?)",
                           (self.tag(b'who', item['message_id']), tag, frame['seen'])).fetchone():
            self._over(tag, 'waiting')
            return True
        self.db.execute("UPDATE added SET state='given',at=? WHERE id=?", (now(), tag))
        self.db.execute("UPDATE replies SET state='given' WHERE id=?", (tag,))
        return False

    def _over(self, tag, end, **more):
        """The result, for the device that asked."""
        state, frame = self._added(tag)
        frame['result'] = dict(more, **{'is': end})
        if state == 'unsure':  # the device has that already, and hears the rest too
            self.db.execute('INSERT OR IGNORE INTO asked(id,device,frame) VALUES (?,?,NULL)', (tag, frame['device']))
        self.db.execute('UPDATE added SET state=?,at=?,frame=? WHERE id=?', (
            {'sent': 'waiting', 'added': 'accepted', 'unsure': 'unsure'}.get(end, 'nothing'), now(), bridge.seal(self.key, frame), tag))
        item = dict(frame['item'], text='', added=frame['result'], **({'later': True} if state == 'unsure' else {}))
        self.db.execute('UPDATE replies SET state=?,frame=? WHERE id=?', (ENDS[end], bridge.seal(self.key, item), tag))
        if end == 'sent':
            self._say_request(frame, 'waiting')

    def is_add(self, tag):
        with self.lock:
            return self._added(tag)[0] is not None

    def complete_add(self, tag, status, add=None):
        if not add:
            add = {'is': PLAINLY[status]}
            status = ENDS[add['is']]
        add = dict(add)
        bridge.shape(add, {'is'}, {'until_ms', 'words', 'thread_id', 'contact'})
        check(ENDS.get(add['is']) == status)
        if 'until_ms' in add:
            bridge.number(add['until_ms'], 1, now() + 366 * bridge.DAY)
        if 'words' in add:
            bridge.line(add['words'], 500)
            add['words'] = cut(add['words'], 240)
        for key in ('thread_id', 'contact'):
            if key in add:
                bridge.slug(add[key])
        with self.lock, self.db:
            state, frame = self._added(tag)
            if frame.get('result') == add:
                return
            check(state in ('given', 'unsure'))
            self._over(tag, add.pop('is'), **add)

    def adding_session(self, session):
        """A new run of the connector: what the one before had is over. Nobody knows how far it got."""
        for tag, in self.db.execute("SELECT id FROM replies WHERE state='given' AND holder IS NOT ?", (session,)).fetchall():
            self._over(tag, 'unsure')
        for device, one in list(self.searches.items()):
            if one['session'] not in (None, session):
                self._answer(device, {'is': 'failed'})

    def tend_requests(self):
        with self.lock, self.db:
            for tag, in self.db.execute("SELECT id FROM replies WHERE state='given' AND lease<=?", (now(),)).fetchall():
                self._over(tag, 'unsure')
            for tag, in self.db.execute("SELECT id FROM added WHERE state='asked' AND at<=?", (now() - KNOWN * 1000,)).fetchall():
                self._over(tag, 'expired')
            for tag, in self.db.execute("SELECT id FROM added WHERE state='waiting' AND at<=?", (now() - MONTH,)).fetchall():
                self._became(tag, 'expired')
            self.db.execute("DELETE FROM added WHERE state NOT IN ('asked','given','waiting') AND at<=?", (now() - MONTH,))
            for device, one in list(self.searches.items()):
                if one['until'] <= time.monotonic():
                    del self.searches[device]

    def _became(self, tag, state, **more):
        before, frame = self._added(tag)
        check(before not in ('asked', 'given'))  # first the result
        again = before == state == 'accepted' and frame.get('result', {}).get('is') != 'added'  # the chat may come later
        late = before in ('expired', 'declined') and state == 'accepted'  # they changed their mind, or took more than a month
        if before not in ('waiting', 'unsure') and not again and not late:
            return False
        self.db.execute('UPDATE added SET at=CASE WHEN state=?1 THEN at ELSE ?2 END,state=?1 WHERE id=?3', (state, now(), tag))
        return self._say_request(frame, state, **more, **({'alert': True} if state == 'accepted' and not again else {}))

    def request_said(self, event):
        """What the app says became of a request."""
        with self.lock, self.db:
            more = {key: event[key] for key in ('contact', 'thread_id') if key in event}
            return self._became(self.tag(b'reply', event['event_id']), event['state'], **more)

    def _say_request(self, frame, state, **more):
        row = self.db.execute('SELECT frame FROM log WHERE message=? AND record IS NOT NULL', (self.tag(b'app', '\0icon'),)).fetchone()
        event = dict(more, kind='contact_request', app_name=self._open(row[0])['app_name'] if row else self.called, source=self.source, event_id=frame['reply_id'], state=state, name=frame['name'],
                     rev=self._tick(), timestamp_ms=now(), **({'picture': frame['picture']} if 'picture' in frame else {}))
        return self._take(event, self.event_tag(event))

    def end_adding(self):
        """For an earlier bridge, which knows nothing of all this."""
        with self.lock, self.db:
            for tag, in self.db.execute("SELECT id FROM added WHERE state='asked'").fetchall():
                self._over(tag, 'expired')
            for tag, in self.db.execute("SELECT id FROM replies WHERE state='given'").fetchall():
                self._over(tag, 'unsure')
            for seq, frame in self.db.execute('SELECT seq,frame FROM log WHERE frame IS NOT NULL AND record IS NOT NULL').fetchall():
                event = self._open(frame)
                if event.get('kind') == 'contact_request':
                    self.db.execute('DELETE FROM log WHERE seq=?', (seq,))
                elif event.pop('add_contact', None):
                    self.db.execute('UPDATE log SET frame=? WHERE seq=?', (bridge.seal(self.key, event), seq))
            for tag, frame in self.db.execute("SELECT id,frame FROM replies WHERE frame IS NOT NULL").fetchall():
                item = bridge.unpack(self.key, frame)
                if item.pop('added', None):
                    self.db.execute('UPDATE replies SET frame=? WHERE id=?', (bridge.seal(self.key, item), tag))
            self.db.execute("DELETE FROM told WHERE what='adds'")
