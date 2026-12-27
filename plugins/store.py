"""What the bridge of one app keeps on disk, all sealed: its messages, how far each device got, answers on their way."""
import base64
import collections
import hashlib
import json
import os
import secrets
import shutil
import sqlite3
import threading
import time

import adding
import bridge
from bridge import check, now

KEEP = 200000              # messages kept for devices that connect later
ECHO_WAIT = 60000          # for the source to publish a reply that went out
HOLD = 3600000             # so long the person's own message from the app waits while it may be a reply still going out
MINUTES = 120000           # by so much an app's time of a message may be early: many say only the minute
PICTURES, PREVIEWS = 128 * 1024**2, 256 * 1024**2
SENDING = 2 * bridge.CHUNK * 1024  # bytes of files on their way to a device, at most
SPARE = 1024**3            # disk space never used up
PRIVATE = {'origin', 'ref', 'for_older'}
LOST = 90 * bridge.DAY      # so long the name of a message that has ended is kept, and it stays away
REMINDERS = (30 * 60000, 4 * 3600000)  # after so long the person is reminded of what the app needs them for
SILENT = 300               # seconds without a word from a source that says once a minute that all is well
STOPPED = 120              # and without any sign of life from one that says once a minute that it starts
RESTARTED = 60             # seconds after our own start in which what it said before still counts: it may not have noticed
WRITES, WRITES_AGAIN = 12, 4.5  # seconds: that the person writes counts so long, and is said again
ASKS = {'load', 'contact'}  # features whose actions an earlier helper of ours drops without a word
PART = ('source', 'app_name', 'thread_id', 'thread', 'sender', 'sender_id', 'origin', 'can_reply', 'from_me', 'group', 'history', 'notice', 'edited', 'for_older', 'expires', 'forget')
CARRIED = ('origin', 'sender_id', 'media', 'coming', 'card', 'quote', 'notice', 'expires', 'forget')
NEEDS = {'react': 'react', 'recall': 'recall', 'edit': 'edit', 'read': 'read', 'contact': 'contact'}


class Store(adding.Adding, bridge.Queue):
    def __init__(self, folder, key, source, connection):
        super().__init__(folder, key, source)
        self.people, self.last, self.files = {}, 0, threading.Lock()
        self.types = False  # until our helper says that it passes on who writes
        self.typed, self.writes = collections.deque(maxlen=64), {}  # who writes over there, and where the person does here
        self.link, self.link_said = None, (0, 0)  # what the app last said of its own link, and when
        self.gave = self.began = time.monotonic(), now()  # when it last gave us anything (old messages, too), and our start
        self.starts = True  # until our own helper says that it can't pass on `start`
        self.asks = False  # until it says that it passes on what ASKS stands for
        self.sending = folder / 'sending'
        self.sending.mkdir(mode=0o700, exist_ok=True)
        with self.lock, self.db:
            for table in (
                'log(seq INTEGER PRIMARY KEY AUTOINCREMENT, id BLOB UNIQUE, room BLOB, record BLOB, frame BLOB)',
                # `start`: what came before is history to this device. `cursor`: the last message it was sent.
                'devices(id TEXT PRIMARY KEY, conversation TEXT UNIQUE, name TEXT, connected INTEGER, seen INTEGER, '
                'start INTEGER, cursor INTEGER)',
                # A reply from `device`. echo 1: the source published it. 2: we did, for the other devices.
                'asked(id BLOB PRIMARY KEY, device TEXT, frame BLOB, due INTEGER, echo INTEGER NOT NULL DEFAULT 0)',
                # The message of the app that a reply became.
                'own(id BLOB PRIMARY KEY, message BLOB, frame BLOB)',
                'people(room BLOB PRIMARY KEY, frame BLOB)',
                'told(what TEXT PRIMARY KEY)',
                # A reply whose own message in the app is not known yet, and that message, as long as it may be one of them.
                'undecided(id BLOB PRIMARY KEY, room BLOB, media INTEGER, words BLOB, asked INTEGER, until INTEGER, frame BLOB)',
                'held(seq INTEGER PRIMARY KEY AUTOINCREMENT, id BLOB UNIQUE, message BLOB, room BLOB, frame BLOB)',
                # What the app last said of its own link, for our next start.
                'said(one INTEGER PRIMARY KEY CHECK (one=1), link TEXT NOT NULL, at INTEGER NOT NULL)',
                # When a message disappears. `at` 0: nobody read it yet.
                'ends(message BLOB PRIMARY KEY, room BLOB, at INTEGER NOT NULL, gone INTEGER NOT NULL DEFAULT 0)',
                'images(id BLOB PRIMARY KEY, picture INTEGER, size INTEGER, used INTEGER, frame BLOB)'):
                self.db.execute('CREATE TABLE IF NOT EXISTS ' + table)
            version = self.db.execute('PRAGMA user_version').fetchone()[0]
            if 'can' not in [row[1] for row in self.db.execute('PRAGMA table_info(devices)')]:
                self.db.execute("ALTER TABLE devices ADD can TEXT NOT NULL DEFAULT ''")
            if version < 2:
                # `record`: content of what is replaced as a whole and kept, such as a chat's title. `message`: what it is
                # about. `level`: what an app must understand to get it. `behind`: how far a device got with level 2.
                for column in ('log ADD message BLOB', 'log ADD media BLOB', 'log ADD level INTEGER NOT NULL DEFAULT 1',
                               'devices ADD level INTEGER NOT NULL DEFAULT 1', 'devices ADD behind INTEGER NOT NULL DEFAULT 0'):
                    self.db.execute('ALTER TABLE ' + column)
            for index in ('log_room ON log(room, seq)', 'log_message ON log(message, seq)', 'log_level ON log(level, seq)',
                          'log_media ON log(media) WHERE media IS NOT NULL', 'own_message ON own(message)',
                          'images_used ON images(picture, used, size)'):
                self.db.execute('CREATE INDEX IF NOT EXISTS ' + index)
            if version == 0:
                # A folder with one recipient, from before devices: it keeps its place, and what waited for it.
                if connection.get('recipient'):
                    self.db.execute('INSERT INTO devices(id,conversation,name,connected,seen,start,cursor) VALUES (?,?,?,?,?,0,0)',
                        (secrets.token_hex(8), connection['recipient'], '', connection.get('connected_at', now()), 0))
                waiting = self.db.execute('SELECT id,frame FROM events WHERE frame IS NOT NULL ORDER BY created,rowid')
                for eid, frame in waiting.fetchall():
                    event = self._open(frame)
                    self._take(event, self.event_tag(event))
                self.db.execute('UPDATE events SET frame=NULL')
            elif version == 1:
                for seq, frame in self.db.execute('SELECT seq,frame FROM log').fetchall():
                    event = self._open(frame)
                    self.db.execute('UPDATE log SET message=? WHERE seq=?', (self._about(event), seq))
            self.db.execute('PRAGMA user_version = 2')
            self.before = self.db.execute('SELECT link,at FROM said').fetchone()
            self.called = connection['name']
            self.begin_adding()

    # Names on disk

    def _open(self, frame):
        return bridge.unseal(self.key, frame, self.source, queued=True)

    def _room(self, thread_id):
        return self.tag(b'thread', self.source + '\0' + thread_id)

    def _message(self, thread_id, event_id):
        return self.tag(b'message', thread_id + '\0' + event_id)

    def _about(self, event):
        kind, thread = event.get('kind'), event.get('thread_id', '')
        if kind == 'thread':
            return self._room(thread)
        if kind in ('request', 'contact_request'):
            return self.tag(kind.encode(), event['event_id'])
        if kind == 'read':  # the newest of a chat
            return self.tag(b'read', thread)
        if kind == 'needs_you':  # one at a time
            return self.tag(b'needs_you', '')
        return self._message(thread, event['event_id']) if not kind else self.tag(
            kind.encode(), thread if kind == 'members' else thread + '\0' + event['event_id'])

    def link_now(self):
        """Whether messages come in. A source that says no more that all is well, or that it starts, has stopped."""
        said, (clock, when), longest = self.link, self.link_said, SILENT
        if not said:
            return self._link_before()
        if said['state'] == 'starting':
            (clock, when), longest = max(self.link_said, self.gave), STOPPED
        if said['state'] != 'down' and time.monotonic() - clock > longest:
            return dict(state='down', since_ms=when)
        return said

    def _link_before(self):
        """We have just started and the source has said nothing yet. None: it never did."""
        if not self.before:
            return None
        said, at, clock = json.loads(self.before[0]), self.before[1], time.monotonic()
        if said['state'] == 'down':
            return said
        if clock - self.gave[0] > STOPPED:
            return dict(state='down', since_ms=at if self.gave == self.began else self.gave[1])
        if said['state'] == 'ok' and clock - self.began[0] <= RESTARTED and now() - at <= SILENT * 1000:
            return said
        return dict(state='starting', since_ms=said.get('since_ms', at) if said['state'] == 'starting' else at)

    def writes_here(self, device, found):
        """The chats this device's person writes in now: [{thread_id, what}]."""
        with self.available:
            now_ = {item['thread_id']: item['what'] for item in found if item['what'] in ('text', 'voice') and 'typing' in self._features(item['thread_id'])}
            for thread, what in now_.items():
                self.writes[thread] = dict(self.writes.get(thread, {'given': 0}), device=device, what=what, until=time.monotonic() + WRITES)
            for thread, one in self.writes.items():
                if one['device'] == device and thread not in now_:
                    one['until'] = 0
            if self.writes:
                self.available.notify_all()

    def moment(self, session=None):
        clock, search = time.monotonic(), self.next_search(session)
        if search:
            return search
        for thread, one in list(self.writes.items()):
            on = one['until'] > clock
            if not on:
                del self.writes[thread]
                if not one['given']:
                    continue
            elif one.get('said') == one['what'] and clock - one['given'] < WRITES_AGAIN:
                continue
            one.update(given=clock, said=one['what'])
            return dict(action='typing', source=self.source, reply_id=secrets.token_hex(16), thread_id=thread, event_id='', text=one['what'], on=on, timestamp_ms=now())

    def _tick(self):
        self.last = max(now(), self.last + 1)
        return self.last

    # Messages in

    def push(self, frame):
        event = bridge.unseal(self.key, frame, self.source, longest=bridge.LONGEST)
        check(event.get('kind') != 'members' and not event.get('recalled'))
        self.gave = time.monotonic(), now()
        if event.get('kind') == 'needs_you':
            return self._need(event)
        if event.get('kind') == 'contact_request':
            return self.request_said(event)
        if event.get('kind') == 'link':
            self.link_said = time.monotonic(), now()  # first: link_now() reads both without the lock
            self.link = {key: event[key] for key in ('state', 'since_ms', 'checked_ms') if key in event}
            with self.lock, self.db:
                self.db.execute('INSERT OR REPLACE INTO said VALUES (1,?,?)', (json.dumps(self.link), self.link_said[1]))
            return False  # nothing to give out later
        if event.get('kind') == 'typing':
            about = dict(thread=event['thread_id'], what=event['what'], **({'name': event['name']} if 'name' in event else {}))
            self.typed.append((time.monotonic(), about))
            return False
        eid = self.event_tag(event)
        with self.lock, self.db:
            if self.db.execute('SELECT 1 FROM log WHERE id=?', (eid,)).fetchone():
                return False
            return self._held(event, eid) or self._take_all(event, eid)

    # What the app needs the person for

    def _needed(self):
        row = self.db.execute('SELECT frame FROM log WHERE message=? AND record IS NOT NULL', (self.tag(b'needs_you', ''),)).fetchone()
        return self._open(row[0]) if row else {}

    def _need(self, event):
        with self.lock, self.db:
            old = self._needed()
            same = old.get('event_id') == event['event_id']
            for key in ('since_ms', 'reminder', 'alert'):
                event.pop(key, None)
            if event.get('done'):
                if not same or old.get('done'):
                    return False  # nothing of it is open
            elif same and not old.get('done'):
                about = ('title', 'text', 'text_desktop', 'open', 'thread_id')
                if all(old.get(key) == event.get(key) for key in about):
                    return False
                event.update({key: old[key] for key in ('since_ms', 'reminder') if key in old})
            else:
                event.update(since_ms=now(), alert=True)
            return self._say_need(event)

    def _say_need(self, event):
        event.update(rev=self._tick(), timestamp_ms=now())
        return self._take(event, self.event_tag(event))

    def remind(self):
        with self.lock, self.db:
            event = self._needed()
            if not event or event.get('done'):
                return
            due = sum(now() - event['since_ms'] >= wait for wait in REMINDERS)
            if due > event.get('reminder', 0):
                self._say_need(dict(event, reminder=due, alert=True))

    def _take_all(self, event, eid):
        """A text too long for one message goes on in others right below it, which belong to it."""
        if event.get('kind', 'recall') != 'recall':
            return self._take(event, eid)
        if len(event.get('text', '')) > bridge.TEXT:
            event.pop('translation', None)  # nobody could say which part of it belongs to which message
        text = event.get('text', '')
        first, *more = bridge.pieces(text, self._features(event['thread_id'])) if len(text) > bridge.TEXT else [text]
        partial = more and event.pop('partial', False)
        if not self._take(dict(event, text=first) if more else event, eid):
            return False
        about = dict(self._latest(event['thread_id'], event['event_id']))
        rev = about.get('rev') or self._tick()
        for number, text in enumerate(more, 1):
            part = {key: about[key] for key in PART if key in about}
            part.update(event_id=self._part(event, number)[0], text=text, update=True, rev=rev, timestamp_ms=event['timestamp_ms'],
                        message_timestamp_ms=about.get('message_timestamp_ms', about['timestamp_ms']) + number,
                        **({'partial': True} if partial and number == len(more) else {}))
            self._take(part, self.event_tag(part))
        number = len(more) + 1
        while event.get('rev'):  # it was longer before
            name, old = self._part(event, number)
            if not old:
                break
            gone = dict(kind='recall', source=self.source, thread_id=event['thread_id'], event_id=name, rev=rev, timestamp_ms=event['timestamp_ms'], removed=True)
            self._take(gone, self.event_tag(gone))
            number += 1
        return True

    def _part(self, event, number):
        """The ID of a part and what it says now. One that was removed stays so: the next one there gets another ID."""
        name = f"{event['event_id']}/{number}"
        while True:
            found = hashlib.sha256(name.encode()).hexdigest()
            old = self._latest(event['thread_id'], found)
            if not old or not old.get('removed'):
                return found, old
            name += '+'

    def _latest(self, thread_id, event_id):
        row = self.db.execute('SELECT frame FROM log WHERE message=? AND frame IS NOT NULL ORDER BY seq DESC LIMIT 1',
                              (self._message(thread_id, event_id),)).fetchone()
        return row and self._open(row[0])

    def _take(self, event, eid):
        kind = event.get('kind')
        if kind in (None, 'recall', 'reactions') and self._ended(event['thread_id'], event['event_id']):
            return False
        if kind == 'read':
            self._read(event['thread_id'], event['event_id'], event['timestamp_ms'])
        if kind == 'recall':
            old = self._latest(event['thread_id'], event['event_id'])
            if not old:  # a reply that no device was told of yet: first that, so that all of them know what is gone
                row = self.db.execute('SELECT asked.id,asked.frame FROM asked JOIN own USING(id) WHERE own.message=? '
                                      'AND echo=0 AND asked.frame IS NOT NULL',
                                      (self._message(event['thread_id'], event['event_id']),)).fetchone()
                if row:
                    self._echo(*row)
                    old = self._latest(event['thread_id'], event['event_id'])
            if not old or old.get('removed') or old.get('recalled') and not event.get('removed'):
                return False
            for gone in ('translation', 'media', 'coming', 'card', 'quote', 'mentions', 'mentions_me', 'edited', 'history', 'partial'):
                old.pop(gone, None)
            old.setdefault('message_timestamp_ms', old['timestamp_ms'])
            event = dict(old, text='Message taken back', update=True, recalled=True, rev=event['rev'],
                         timestamp_ms=event['timestamp_ms'], **{key: True for key in ('history', 'removed') if event.get(key)})
        elif kind == 'reactions':
            self._names_in_reactions(event)
        elif not kind and not self._fill(event):
            return False
        about, record = self._about(event), None
        if event.get('kind'):
            record = self.tag(b'content', bridge.encode({**event, 'timestamp_ms': 0, **({'rev': 0} if 'rev' in event else {})}).decode())
            if event['kind'] != 'members':
                last = self.db.execute('SELECT record FROM log WHERE message=? AND record IS NOT NULL', (about,)).fetchone()
                if last and last[0] == record:
                    return False  # it says nothing new
                self.db.execute('DELETE FROM log WHERE message=? AND record IS NOT NULL', (about,))
        if 'expires' in event and not kind:
            self.db.execute('INSERT INTO ends(message,room,at) VALUES (?,?,?) ON CONFLICT DO UPDATE SET at=excluded.at',
                            (about, self._room(event['thread_id']), event['expires'].get('at_ms', 0)))
        media = event.get('media')
        seq = self.db.execute('INSERT INTO log(id,room,record,frame,message,media,level) VALUES (?,?,?,?,?,?,?)', (
            eid, self._room(event.get('thread_id', '')), record, bridge.seal(self.key, event), about,
            media and self.tag(b'media', media['id']), 1 if event.get('kind', 'thread') == 'thread' else 2)).lastrowid
        if event.get('update'):
            # What it replaces is not needed any more, once every device had it.
            had = self.db.execute('SELECT min(cursor) FROM devices').fetchone()[0]
            self.db.execute('UPDATE log SET frame=NULL,media=NULL WHERE message=? AND seq<? AND seq<=?',
                            (about, seq, seq if event.get('recalled') or had is None else had))
        if seq % 256 == 0:
            self.db.execute('DELETE FROM log WHERE seq<=? AND record IS NULL', (seq - KEEP,))
        if 'reply_id' in event and not event.get('removed'):
            tag, echo = self.tag(b'reply', event['reply_id']), self._echo_id(event['reply_id'])
            self._own(event['reply_id'], event['thread_id'], event['event_id'], event.get('origin'))
            asked = self.db.execute('SELECT echo FROM asked WHERE id=?', (tag,)).fetchone()
            if asked and (asked[0] == 0 or asked[0] == 2 and event['event_id'] != echo):
                self.db.execute('UPDATE asked SET echo=1,frame=NULL WHERE id=?', (tag,))
            if asked and asked[0] == 2 and event['event_id'] != echo:  # the others have it from the source now
                self._take_back_echo(event['thread_id'], echo)
            if event['event_id'] != echo:
                self._decided(tag)
        return True

    def _take_back_echo(self, thread_id, echo):
        gone = dict(kind='recall', source=self.source, thread_id=thread_id, event_id=echo, rev=self._tick(), timestamp_ms=now(), removed=True)
        self._take(gone, self.event_tag(gone))

    # The person's own message while it may be a reply of ours

    def _held(self, event, eid):
        """True if it waits. Given out before anyone knows that it is a reply, it would stand there twice."""
        if event.get('kind') not in (None, 'recall', 'reactions'):
            return False
        message = self._message(event['thread_id'], event['event_id'])
        if not self.db.execute('SELECT 1 FROM held WHERE message=?', (message,)).fetchone():
            if not self._may_be_reply(event):
                return False
        elif 'reply_id' in event:
            self._let_go(message, event['reply_id'])
            return bool(self.db.execute('SELECT 1 FROM log WHERE id=?', (eid,)).fetchone())
        self.db.execute('INSERT OR IGNORE INTO held(id,message,room,frame) VALUES (?,?,?,?)',
                        (eid, message, self._room(event['thread_id']), bridge.seal(self.key, event)))
        return True

    def _may_be_reply(self, event):
        at = event.get('message_timestamp_ms', event['timestamp_ms'])
        if event.get('kind') or not event.get('from_me') or 'reply_id' in event or event.get('history') or now() - at >= HOLD:
            return False
        message = self._message(event['thread_id'], event['event_id'])
        if self.db.execute('SELECT 1 FROM own WHERE message=?', (message,)).fetchone() or self._latest(event['thread_id'], event['event_id']):
            return False
        media = any(key in event for key in ('media', 'coming', 'card'))
        return bool(self.db.execute('SELECT 1 FROM undecided WHERE room=? AND until>? AND asked<=? AND media=? AND (media=1 OR words=?)', (
            self._room(event['thread_id']), now(), at + MINUTES, media, self.tag(b'words', event['text'].strip()))).fetchone())

    def _let_go(self, message, reply_id=None):
        rows = self.db.execute('SELECT id,frame FROM held WHERE message=? ORDER BY seq', (message,)).fetchall()
        self.db.execute('DELETE FROM held WHERE message=?', (message,))
        for eid, frame in rows:
            event = bridge.unseal(self.key, frame, self.source, queued=True, longest=bridge.LONGEST)
            if reply_id and not event.get('kind'):
                event['reply_id'] = reply_id
            self._take_all(event, eid)

    def _decided(self, tag):
        if self.db.execute('DELETE FROM undecided WHERE id=?', (tag,)).rowcount:
            self._look_at_held()

    def _look_at_held(self):
        """What can't be a reply any more, or waited long enough, is a message of its own."""
        for message, frame, _ in self.db.execute('SELECT message,frame,min(seq) FROM held GROUP BY message ORDER BY min(seq)').fetchall():
            if not self._may_be_reply(bridge.unseal(self.key, frame, self.source, queued=True, longest=bridge.LONGEST)):
                self._let_go(message)

    def let_all_go(self):
        """For an earlier bridge, which does not know that some wait."""
        with self.lock, self.db:
            for message, in self.db.execute('SELECT message FROM held GROUP BY message ORDER BY min(seq)').fetchall():
                self._let_go(message)

    def _fill(self, event):
        """Completes a message with what is known here, so that every device gets it whole."""
        thread = event['thread_id']
        if event.get('update'):
            old = self._latest(thread, event['event_id'])
            if old:
                if old.get('recalled') or old.get('rev', 0) > event['rev']:
                    return False
                shown = [key for key in ('media', 'coming', 'card') if key in event]
                if event['text'] == old['text']:
                    if 'translation' in event and not shown:  # only that came: what else is known about the words stays
                        for key in ('edited', 'mentions', 'mentions_me'):
                            if key in old:
                                event.setdefault(key, old[key])
                    elif 'translation' in old:
                        event.setdefault('translation', old['translation'])
                for key in CARRIED:
                    if key in old and not (shown and key in ('media', 'coming', 'card')):
                        event.setdefault(key, old[key])
                if shown == ['card'] and 'id' not in event['card'] and 'media' in old:
                    # It had a picture: that is the card's, and older apps go on showing it.
                    if old['media']['kind'] == 'photo' and 'sticker' not in old['media']:
                        event['media'] = {k: v for k, v in old['media'].items() if k != 'caption'}
                if shown == ['coming'] and event['coming'] and old.get('coming', {}).get('kind') == event['coming']['kind']:
                    event['coming'] = {**{k: old['coming'][k] for k in ('width', 'height') if k in old['coming']}, **event['coming']}
                if not shown and event['text'] != old['text']:
                    for key in ('media', 'card'):
                        if key in event:
                            event[key] = {k: v for k, v in event[key].items() if k != 'caption'}
                if 'card' in shown and 'card' in old:  # what became known since, on top of what was
                    gone = {'caption', 'resolve', *(('id', 'has_preview') if 'media' in event else ())}
                    event['card'] = {**{k: v for k, v in old['card'].items() if k not in gone}, **event['card']}
                if 'expires' in old:  # the earliest end counts
                    both = old['expires'], event['expires']
                    known = [one['at_ms'] for one in both if 'at_ms' in one]
                    event['expires'] = dict(after_s=min(one['after_s'] for one in both), **({'at_ms': min(known)} if known else {}))
                event.setdefault('message_timestamp_ms', old.get('message_timestamp_ms', old['timestamp_ms']))
                if event.get('from_me') and 'reply_id' in old:
                    event.setdefault('reply_id', old['reply_id'])
        if event.get('notice') is False:
            del event['notice']
        if event.get('from_me') and 'reply_id' not in event:
            row = self.db.execute('SELECT frame FROM own WHERE message=?', (self._message(thread, event['event_id']),)).fetchone()
            if row:
                event['reply_id'] = bridge.unpack(self.key, row[0])['reply_id']
        known = self._people(thread) if 'mentions' in event else {}
        for person in event.get('mentions', []):
            person.setdefault('name', known.get(person['id'], {}).get('name', person['id']))
            if known.get(person['id'], {}).get('me'):
                event['mentions_me'] = True
        quote = event.get('quote')
        if quote and 'event_id' in quote and 'text' not in quote:
            quoted = self._latest(thread, quote['event_id'])
            if quoted and 'expires' not in quoted:  # of one that disappears no copy stays in the answer
                text = bridge.plain_words(quoted['text'].strip())
                if 'caption' in quoted.get('card', {}):
                    text = quoted['card']['title']
                quote.update(sender=quoted['sender'], text=text if len(text) <= 240 else text[:239].rstrip() + '…')
        for key in ('media', 'card'):
            preview = event.get(key, {}).pop('preview', None)
            if preview:
                self._keep_image(event[key]['id'], 'preview', base64.b64decode(preview))
                event[key]['has_preview'] = True
        return True

    def _names_in_reactions(self, event):
        known = self._people(event['thread_id'])
        for reaction in event['reactions']:
            for person in reaction.get('by', []):
                person.setdefault('name', known.get(person['id'], {}).get('name', person['id']))
                if known.get(person['id'], {}).get('me'):
                    reaction['me'] = True
            reaction['by'] = reaction.get('by', [])[:20]
        if len(bridge.encode(event)) > 24000:
            for reaction in event['reactions']:
                reaction['by'] = []

    # Members, pictures

    def _people(self, thread_id):
        if thread_id not in self.people:
            row = self.db.execute('SELECT frame FROM people WHERE room=?', (self._room(thread_id),)).fetchone()
            if len(self.people) > 200:
                self.people.clear()
            self.people[thread_id] = bridge.open_binary(self.key, row[0])[0] if row else {}
        return self.people[thread_id]

    def take_binary(self, path, fields, data):
        fields.pop('timestamp_ms')
        self.gave = time.monotonic(), now()
        if path == '/v1/files':
            return self._piece(data, **fields)
        if path == '/v1/pictures':
            bridge.shape(fields, {'id'})
            check(len(data) <= bridge.PICTURE_MAX and bridge.is_image(data))
            check(hashlib.sha256(data).hexdigest()[:32] == fields['id'])
            with self.lock, self.db:
                return self._keep_image(fields['id'], 'original', data)
        bridge.shape(fields, {'thread_id', 'members', 'complete', 'left'})
        bridge.slug(fields['thread_id'])
        bridge.people(fields['members'], 5000, optional=bridge.CONTACT if fields['thread_id'] == bridge.CONTACTS else bridge.MEMBER)
        bridge.people([{'id': i} for i in fields['left']], 5000)
        check(all('name' in m for m in fields['members']) and type(fields['complete']) is bool)
        if not self.starts:  # nobody is offered what would never arrive. After an update of the helper the next list says it.
            for member in fields['members']:
                member.pop('start', None)
        with self.lock, self.db:
            self._set_members(**fields)

    def _set_members(self, thread_id, members, complete, left):
        people, changes = dict(self._people(thread_id)), []
        for member in members:
            about = {k: v for k, v in member.items() if k != 'id'}
            if people.get(member['id']) != about:
                people[member['id']] = about
                changes.append(member)
        ids = {m['id'] for m in members}
        for i, about in list(people.items()):
            if not about.get('left') and i not in ids and (complete or i in left):
                people[i] = dict(name=about['name'], left=True)
                changes.append(dict(id=i, **people[i]))
        if not changes:
            return
        about = self.tag(b'members', thread_id)
        if self.db.execute('SELECT count(*) FROM log WHERE message=?', (about,)).fetchone()[0] > 20 + len(people) // 50:
            self.db.execute('DELETE FROM log WHERE message=?', (about,))
            changes = [dict(id=i, **a) for i, a in people.items()]
        self.db.execute('INSERT OR REPLACE INTO people VALUES (?,?)',
                        (self._room(thread_id), bridge.seal_binary(self.key, people)))
        self.people[thread_id] = people
        while changes:
            page = changes[:100]
            while len(bridge.encode(page)) > 20000:
                page = page[:len(page) // 2]
            changes = changes[len(page):]
            event = dict(kind='members', source=self.source, thread_id=thread_id, event_id=about.hex(),
                         timestamp_ms=self._tick(), members=page)
            self._take(event, self.event_tag(event))

    def _keep_image(self, image, part, data):
        tag, picture = self.tag(b'image', part + image), part == 'original'
        self.db.execute('INSERT OR REPLACE INTO images VALUES (?,?,?,?,?)',
                        (tag, picture, len(data), now(), bridge.seal_binary(self.key, {}, data)))
        used = self.db.execute('SELECT total(size),count(*) FROM images WHERE picture=?', (picture,)).fetchone() \
            if secrets.randbelow(64) == 0 else (0, 0)
        most = PICTURES if picture else PREVIEWS
        if used[0] > most:
            self.db.execute('DELETE FROM images WHERE id IN (SELECT id FROM images WHERE picture=? ORDER BY used LIMIT ?)',
                            (picture, max(1, used[1] // 10)))

    def _image(self, image, part):
        tag = self.tag(b'image', part + image)
        row = self.db.execute('SELECT frame FROM images WHERE id=?', (tag,)).fetchone()
        if row:
            self.db.execute('UPDATE images SET used=? WHERE id=?', (now(), tag))
            return bridge.open_binary(self.key, row[0])[1]

    # Devices

    def devices(self):
        with self.lock:
            rows = self.db.execute('SELECT id,conversation,name,connected,seen,level,can FROM devices ORDER BY connected,id')
            return [dict(zip(('id', 'conversation', 'name', 'connected', 'seen', 'level', 'can'), (*row[:6], set(row[6].split())))) for row in rows]

    def connect(self, conversation, name):
        with self.lock, self.db:
            top = self.db.execute('SELECT coalesce(max(seq),0) FROM log').fetchone()[0]
            self.db.execute('INSERT INTO devices(id,conversation,name,connected,seen,start,cursor) VALUES (?,?,?,?,?,?,0) '
                            'ON CONFLICT(conversation) DO UPDATE SET '
                            'name=excluded.name,connected=excluded.connected,seen=excluded.seen',
                            (secrets.token_hex(8), conversation, name, now(), now(), top))
            return self.db.execute('SELECT id FROM devices WHERE conversation=?', (conversation,)).fetchone()[0]

    def seen(self, conversation, name=None):
        with self.lock, self.db:
            self.db.execute('UPDATE devices SET seen=?,name=coalesce(?,name) WHERE conversation=?',
                            (now(), name, conversation))

    def understands(self, device, level):
        with self.lock, self.db:
            self.db.execute('UPDATE devices SET level=? WHERE id=?', (level, device))

    def learned(self, device, can):
        """What this device can do beyond its level, in its own words."""
        known = ' '.join(sorted({one for one in can if type(one) is str and bridge.SLUG.fullmatch(one)}))
        with self.lock, self.db:
            before = self.db.execute('SELECT can FROM devices WHERE id=?', (device,)).fetchone()
            self.db.execute('UPDATE devices SET can=? WHERE id=?', (known, device))
            if before and 'expires' in known.split() and 'expires' not in before[0].split():
                self._again(lambda event: 'expires_s' in event)  # how long messages have in a chat was left out for it

    def can(self):
        """What every connected device can do."""
        found = [device['can'] for device in self.devices()]
        return sorted(set.intersection(*found)) if found else []

    def helper_knows(self, capabilities):
        """What our own helper passes on. Once it knows more than before, the chats that need it are given out again."""
        self.starts = 'contacts.linked' in capabilities
        self.asks = 'chat.coming' in capabilities
        self.types = 'chat.typing' in capabilities
        self.adds = 'contacts.add' in capabilities
        with self.lock, self.db:
            self._say_adds()
            if not self.types:
                self.db.execute("DELETE FROM told WHERE what='types'")
            elif self.db.execute("INSERT OR IGNORE INTO told VALUES ('types')").rowcount:
                self._again(lambda event: 'typing' in event.get('features', ()))
            if not self.asks:
                self.db.execute("DELETE FROM told WHERE what='asks'")
                return
            if not self.db.execute("INSERT OR IGNORE INTO told VALUES ('asks')").rowcount:
                return
            self._again(lambda event: ASKS & set(event.get('features', ())))

    def _again(self, wanted):
        """Gives out these chats again, as they are."""
        for seq, frame in self.db.execute('SELECT seq,frame FROM log WHERE level=1 AND record IS NOT NULL AND frame IS NOT NULL').fetchall():
            event = self._open(frame)
            if event.get('kind') == 'thread' and wanted(event):
                self.db.execute('DELETE FROM log WHERE seq=?', (seq,))
                event['timestamp_ms'] = self._tick()
                self._take(event, self.event_tag(event))

    def forget_device(self, device):
        with self.lock, self.db:
            self.db.execute('DELETE FROM devices WHERE id=?', (device,))

    def next(self, device, most=64):
        """[(position, event)] that this device gets next. The event is None where there is nothing for it."""
        with self.lock, self.db:
            row = self.db.execute('SELECT start,cursor,level,behind,can FROM devices WHERE id=?', (device,)).fetchone()
            if not row:
                return []
            start, cursor, level, behind, can = row
            can = can.split()
            rows = 'SELECT seq,frame FROM log WHERE frame IS NOT NULL AND '
            found = []
            if level > 1 and behind < cursor:  # its app was updated: what the older one could not show
                found = self.db.execute(rows + 'level=2 AND seq>? AND seq<=? ORDER BY seq LIMIT ?',
                                        (behind, cursor, most)).fetchall()
                if not found:
                    self.db.execute('UPDATE devices SET behind=cursor WHERE id=?', (device,))
            if not found:
                found = self.db.execute(rows + 'seq>? AND level<=? ORDER BY seq LIMIT ?', (cursor, level, most)).fetchall()
            if not found:
                top = self.db.execute('SELECT max(seq) FROM log').fetchone()[0] or 0
                if top > cursor:
                    self._sent(device, top)
            return [(seq, self._for_device(device, seq, self._open(frame), seq <= start, level, can)) for seq, frame in found]

    def _for_device(self, device, seq, event, old, level, can):
        if event.get('kind') == 'read' and 'read' not in can:
            return None
        if 'expires' not in can:
            if 'expires' in event:  # it would stay there for good
                return None
            event.pop('expires_s', None)
        if event.get('for_older') and level > 2:
            return None
        if 'reply_id' in event:
            asked = self.db.execute('SELECT device,echo FROM asked WHERE id=?',
                                    (self.tag(b'reply', event['reply_id']),)).fetchone()
            # What we published for the others is not for the device that wrote it.
            if asked and asked[0] == device and event['event_id'] == self._echo_id(event['reply_id']):
                return None
        if old and 'kind' not in event:
            event['history'] = True
        if not self.asks and ASKS & set(event.get('features', ())):  # nobody is offered what would never arrive
            event['features'] = [feature for feature in event['features'] if feature not in ASKS]
        if not self.adds:
            event.pop('add_contact', None)
        if not self.types and 'typing' in event.get('features', ()):
            event['features'] = [feature for feature in event['features'] if feature != 'typing']
        media = event.get('media') or event.get('card')
        if media:
            media.pop('ref', None)
            if media.get('has_preview') and level > 1 and not event.get('history'):
                preview = self._image(media['id'], 'preview')
                if preview:
                    media['preview'] = base64.b64encode(preview).decode()
        if 'expires' in event:
            event['forget'] = True
        return {k: v for k, v in event.items() if k not in PRIVATE}

    def _sent(self, device, seq):
        self.db.execute('UPDATE devices SET behind=CASE WHEN level>1 THEN ?2 ELSE behind END,cursor=max(cursor,?2) WHERE id=?1',
                        (device, seq))

    def sent(self, device, seq):
        with self.lock, self.db:
            self._sent(device, seq)

    # Answers

    def _echo_id(self, reply_id):
        return self.tag(b'echo', reply_id).hex()

    def _own(self, reply_id, thread_id, event_id, origin=None):
        fields = dict(reply_id=reply_id, event_id=event_id, **({'origin': origin} if origin else {}))
        self.db.execute('INSERT OR REPLACE INTO own VALUES (?,?,?)', (
            self.tag(b'reply', reply_id), self._message(thread_id, event_id), bridge.seal(self.key, fields)))

    def _features(self, thread_id):
        row = self.db.execute('SELECT frame FROM log WHERE message=? AND record IS NOT NULL', (self._room(thread_id),)).fetchone()
        return self._open(row[0]).get('features', []) if row else []

    def asked(self, item, device):
        """An answer or a wish of a device. It goes to the source, unless the chat does not offer that."""
        tag = self.tag(b'reply', item['reply_id'])
        with self.lock, self.db:
            if self.db.execute('SELECT 1 FROM replies WHERE id=?', (tag,)).fetchone():
                return
            action, state = item.get('action'), 'pending'
            if action == 'read':
                self._read(item['thread_id'], item['event_id'], min(item['timestamp_ms'], now()))
            self.db.execute('INSERT OR IGNORE INTO asked(id,device,frame) VALUES (?,?,?)',
                            (tag, device, None if action else bridge.seal(self.key, item)))
            try:
                item, state = self._look_up(item, device)
            except (ValueError, KeyError, TypeError):
                item = dict({k: item[k] for k in bridge.PLAIN}, action=action or 'message')
                state = 'expired' if action == 'add' else 'failed'
            if not action and state == 'pending':
                self.db.execute('INSERT OR IGNORE INTO undecided VALUES (?,?,?,?,?,?,NULL)', (
                    tag, self._room(item['thread_id']), 'media' in item, self.tag(b'words', item['text'].strip()), now(), now() + bridge.REPLY_AGE))
        self.enqueue_reply(item, state)

    def _look_up(self, item, device):
        """With what the source needs to know: its own ID of the message meant, the reference of a file."""
        if set(item) == bridge.PLAIN:
            return item, 'pending'
        action, thread = item.get('action'), item['thread_id']
        was = [thread, item['event_id']]  # as the device said it: what the result is about
        known = {'action', 'media', 'quote', 'mentions', 'emoji', 'on', 'target_reply_id', 'media_id', 'part', 'expires', 'remark'}
        check(bridge.PLAIN <= set(item) <= bridge.PLAIN | known)
        item = dict(item, was=was)
        if action == 'fetch':
            check(item['part'] in ('original', 'preview'))
            bridge.token(item['media_id'])
            image = self._image(item['media_id'], item['part'])
            if image is not None:
                with open(os.open(self._file(item['reply_id']), os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), 'wb') as f:
                    f.write(image)
                return item, 'sending'
            row = self.db.execute('SELECT frame FROM log WHERE media=? AND frame IS NOT NULL ORDER BY seq DESC LIMIT 1',
                                  (self.tag(b'media', item['media_id']),)).fetchone()
            event = row and self._open(row[0])
            if not event:
                return item, 'gone'
            if event['media'].get('ref') == bridge.SMALL:
                image = self._image(item['media_id'], 'preview')
                if image is None:
                    return item, 'gone'
                with open(os.open(self._file(item['reply_id']), os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), 'wb') as f:
                    f.write(image)
                return item, 'sending'
            item.update(thread_id=event['thread_id'], event_id=event['event_id'], media={
                k: v for k, v in event['media'].items() if k in ('kind', 'name', 'size', 'ref')})
            if 'origin' in event:
                item['message_id'] = event['origin']
            return item, 'pending'
        if action in ('accept', 'decline'):
            return item, 'pending'
        if action == 'add':
            check(thread == bridge.CONTACTS)
            return self._look_up_add(item, device)
        if action == 'start':
            about = self._people(thread).get(item['event_id'], {}) if thread == bridge.CONTACTS else {}
            return item, 'pending' if about.get('start') else 'gone'
        if action == 'resolve' and not thread:  # so every helper passes it on
            open_ = self._needed()
            item['action'] = 'needs_you_tap'
            return item, 'pending' if open_.get('event_id') == item['event_id'] and not open_.get('done') else 'gone'
        if action in ('resolve', 'load'):
            event = self._latest(thread, item['event_id'])
            if not event or not (event.get('card', {}).get('resolve') if action == 'resolve' else event.get('coming') or event.get('partial')):
                return item, 'gone'
            if 'origin' in event:
                item['message_id'] = event['origin']
            return item, 'pending'
        features = self._features(thread)
        if action:
            check(NEEDS[action] in features)
            if action == 'contact':
                return item, 'pending'
            about = item['event_id']
            if 'target_reply_id' in item:
                bridge.token(item['target_reply_id'])
                row = self.db.execute('SELECT frame FROM own WHERE id=?', (self.tag(b'reply', item['target_reply_id']),)).fetchone()
                own = bridge.unpack(self.key, row[0]) if row else {}
                item['event_id'] = about = own.get('event_id', '')
                if 'origin' in own:
                    item['message_id'] = own['origin']
            if action == 'react':
                check(type(item['on']) is bool)
                if item['on'] or item['emoji'] != '':  # taken back: whichever it was
                    bridge.line(item['emoji'], 32)
            check(action != 'edit' or item['text'].strip())
        else:
            about = item.get('quote', {}).get('event_id')
            check('quote' not in item or 'quote' in features and bridge.SLUG.fullmatch(about))
            mentions = item.pop('mentions', [])
            if 'mention' in features:  # otherwise only the words go
                bridge.people(mentions, 50)
                named = bridge.named(item['text'], {m['id']: m['name'] for m in mentions if 'name' in m}, self._people(thread))
                mentions = [m for m in mentions if m['id'] in named]
                if mentions:
                    item['mentions'] = mentions
            media = item.get('media')
            if media:
                check({'video': 'photo'}.get(media['kind'], media['kind']) in features and type(media['path']) is str)
                item['path'] = media['path']
                item['media'] = {k: v for k, v in media.items() if k != 'path'}
            check(media or item['text'].strip())
            if 'expires' in item:
                bridge.shape(item['expires'], {'after_s'})
                bridge.number(item['expires']['after_s'], 1, bridge.STAY)
        if about and 'message_id' not in item:
            event = self._latest(thread, about)
            if event and 'origin' in event:
                item['message_id'] = event['origin']
        return item, 'pending'

    def asked_by(self, reply_id):
        with self.lock:
            row = self.db.execute('SELECT device FROM asked WHERE id=?', (self.tag(b'reply', reply_id),)).fetchone()
        return row and row[0]

    def complete(self, reply_id, status, message=None, add=None):
        tag = self.tag(b'reply', reply_id)
        if self.is_add(tag):
            return self.complete_add(tag, status, add)
        check(add is None)
        with self.lock, self.db:
            # It was handed over, and only now it is known whether it went out: the device that wrote it hears that, too.
            row = self.db.execute('SELECT frame FROM undecided WHERE id=? AND frame IS NOT NULL', (tag,)).fetchone()
            if status == 'failed':
                self.db.execute('UPDATE asked SET due=NULL WHERE id=? AND echo=0', (tag,))
            if row and status == 'failed' and self.db.execute('UPDATE asked SET echo=1 WHERE id=? AND echo=2', (tag,)).rowcount:
                self._take_back_echo(bridge.unpack(self.key, row[0])['thread_id'], self._echo_id(reply_id))
            if row and status in ('sent', 'failed'):
                self.db.execute("UPDATE replies SET state=?,frame=? WHERE id=? AND state IN ('submitted','done')", (status, row[0], tag))
        super().complete(reply_id, status)
        with self.lock, self.db:
            if status == 'submitted':
                row = self.db.execute("SELECT frame FROM replies WHERE id=? AND state='submitted'", (tag,)).fetchone()
                if row:
                    item = dict(bridge.unpack(self.key, row[0]), later=True)
                    self.db.execute('UPDATE undecided SET frame=? WHERE id=?', (bridge.seal(self.key, item), tag))
            if status in ('sent', 'submitted'):
                # One that has a name already can't be taken back from the others: they wait until it surely went out.
                due = now() + (HOLD if message and status == 'submitted' else ECHO_WAIT)
                # Only `sent` brings that forward. A name that comes with a second `submitted` moves it to the hour.
                new = 'min(coalesce(due,?1),?1)' if status == 'sent' else '?1' if message else 'coalesce(due,?1)'
                self.db.execute(f'UPDATE asked SET due={new} WHERE id=?2 AND echo=0 AND frame IS NOT NULL', (due, tag))
                self.db.execute('UPDATE undecided SET until=? WHERE id=?', (now() + (HOLD if status == 'submitted' else ECHO_WAIT), tag))
            else:
                self._decided(tag)
            if message:
                bridge.shape(message, {'thread_id', 'event_id', 'origin'})
                for key in ('thread_id', 'event_id'):
                    bridge.slug(message[key])
                check(type(message['origin']) is str and 0 < len(message['origin']) <= 1024)
                self._own(reply_id, **message)
                self._let_go(self._message(message['thread_id'], message['event_id']), reply_id)
                if status == 'submitted':  # nothing waits for it any more, but how it ended is still to come
                    self.db.execute('UPDATE undecided SET media=2 WHERE id=?', (tag,))
                    self._look_at_held()
                else:
                    self._decided(tag)
                event = self._latest(message['thread_id'], message['event_id'])
                if event and event.get('from_me') and 'reply_id' not in event:
                    # Published before anyone knew that it is this reply.
                    event.setdefault('message_timestamp_ms', event['timestamp_ms'])
                    event.update(reply_id=reply_id, update=True, rev=self._tick(), timestamp_ms=now())
                    self._take(event, self.event_tag(event))

    def finish(self, reply_id, status=None):
        super().finish(reply_id, status)
        with self.lock, self.db:
            self.db.execute('DELETE FROM asked WHERE id=? AND frame IS NULL AND echo=0', (self.tag(b'reply', reply_id),))

    def publish_echoes(self):
        """A reply that went out and that the source did not publish: the other devices get it from us."""
        with self.lock, self.db:
            rows = self.db.execute('SELECT id,frame FROM asked WHERE echo=0 AND due<=? AND frame IS NOT NULL', (now(),))
            for tag, frame in rows.fetchall():
                self._echo(tag, frame)
            self.db.execute('DELETE FROM undecided WHERE until<=?', (now(),))
            self._look_at_held()

    def _echo(self, tag, frame):
        reply = bridge.unpack(self.key, frame)
        thread = reply['thread_id']
        last = self.db.execute('SELECT frame FROM log WHERE room=? AND frame IS NOT NULL AND level=1 '
                               'ORDER BY seq DESC LIMIT 1', (self._room(thread),)).fetchone()
        # Where the source said which message it became, all devices get it as that one, also the one that wrote it:
        # corrections and reactions find it. Otherwise under a name of ours, only for the others.
        row = self.db.execute('SELECT message,frame FROM own WHERE id=?', (tag,)).fetchone()
        own = bridge.unpack(self.key, row[1]) if row else {}
        known = bool(own) and row[0] == self._message(thread, own['event_id'])
        # Its place is when it went out, not when it was written.
        due = self.db.execute('SELECT due FROM asked WHERE id=?', (tag,)).fetchone()[0]
        self.db.execute('UPDATE asked SET echo=?,frame=NULL WHERE id=?', (1 if known else 2, tag))
        if not last or known and self._latest(thread, own['event_id']):  # nothing to go by, or all have it already
            return
        last, media = self._open(last[0]), reply.get('media')
        event = dict(source=self.source, thread_id=thread, event_id=own['event_id'] if known else self._echo_id(reply['reply_id']),
                     thread=last['thread'], sender='Me', text=reply['text'].strip() and reply['text'] or
                     bridge.MEDIA.get(media and media['kind'], '[Message]'), from_me=True, can_reply=True,
                     reply_id=reply['reply_id'], message_timestamp_ms=due - ECHO_WAIT if due else reply['timestamp_ms'], timestamp_ms=now())
        event.update((k, last[k]) for k in ('app_name', 'group') if last.get(k))
        if known and 'origin' in own:
            event['origin'] = own['origin']
        if 'expires' in reply:
            event['expires'] = dict(reply['expires'], at_ms=now() - ECHO_WAIT + reply['expires']['after_s'] * 1000)
        if 'quote' in reply:
            event['quote'] = {'event_id': reply['quote']['event_id']}
        self._take(bridge.validate(event, self.source), self.event_tag(event))

    # Messages that disappear

    def _ended(self, thread_id, event_id):
        row = self.db.execute('SELECT at,gone FROM ends WHERE message=?', (self._message(thread_id, event_id),)).fetchone()
        return bool(row) and (row[1] or 0 < row[0] <= now())

    def _read(self, thread_id, event_id, at):
        """Everything up to this message was read, here or over there: from then on the time of each one runs."""
        last = self.db.execute('SELECT min(seq) FROM log WHERE message=?', (self._message(thread_id, event_id),)).fetchone()[0]
        for message, in self.db.execute('SELECT message FROM ends WHERE room=? AND at=0 AND gone=0', (self._room(thread_id),)).fetchall():
            first, frame = self.db.execute('SELECT (SELECT min(seq) FROM log WHERE message=?1),frame FROM log WHERE message=?1 '
                                           'AND frame IS NOT NULL ORDER BY seq DESC LIMIT 1', (message,)).fetchone() or (None, None)
            if not frame or not last or first > last:
                continue
            event = self._open(frame)
            event.update(update=True, rev=self._tick(), timestamp_ms=now())
            event['expires'] = dict(event['expires'], at_ms=at + event['expires']['after_s'] * 1000)
            self._take(event, self.event_tag(event))

    def end(self):
        """Takes out what has ended, with everything that was kept about it. The devices do the same by themselves."""
        with self.lock, self.db:
            for message, in self.db.execute('SELECT message FROM ends WHERE gone=0 AND at>0 AND at<=? LIMIT 500', (now(),)).fetchall():
                rows = self.db.execute('SELECT frame FROM log WHERE message=? AND frame IS NOT NULL', (message,)).fetchall()
                for frame, in rows:
                    event = self._open(frame)
                    picture = (event.get('media') or event.get('card') or {}).get('id')
                    if picture:
                        for part in ('original', 'preview'):
                            self.db.execute('DELETE FROM images WHERE id=?', (self.tag(b'image', part + picture),))
                    self.db.execute('DELETE FROM log WHERE message=?', (self.tag(b'reactions', event['thread_id'] + '\0' + event['event_id']),))
                self.db.execute('UPDATE log SET frame=NULL,media=NULL WHERE message=?', (message,))
                self.db.execute('UPDATE ends SET gone=1 WHERE message=?', (message,))
            self.db.execute('DELETE FROM ends WHERE gone=1 AND at<?', (now() - LOST,))

    # Files. In plain only while they travel: from here to a device, and from a device until the source has them.

    def _file(self, reply_id):
        return self.sending / self.tag(b'file', reply_id).hex()

    def _state(self, reply_id):
        with self.lock:
            row = self.db.execute('SELECT id,frame,state,lease FROM replies WHERE id=?', (self.tag(b'reply', reply_id),)).fetchone()
        check(row and row[1] and row[3] > 0)
        return self._reply(row[0], row[1]), row[2]

    def _hold_on(self, reply_id):
        with self.lock, self.db:
            self.db.execute("UPDATE replies SET lease=?,goes_on=? WHERE id=? AND state='pending' AND lease>0",
                            (now()+bridge.REPLY_LEASE, now()+bridge.FILE_GOES_ON, self.tag(b'reply', reply_id)))

    def _piece(self, data, reply_id, offset, size, mark):
        """The next piece of a file asked for with `fetch`. Answers how much of it is here."""
        for value in (reply_id, mark):
            bridge.token(value)
        bridge.number(size, 0, bridge.FILE_MAX)
        item, state = self._state(reply_id)
        check(item.get('action') == 'fetch' and state in ('pending', 'sending'))
        if state == 'sending':
            return {'have': size}
        whole = self._file(reply_id)
        with self.files:
            for other in self.sending.glob(whole.name + '.*'):
                if other.suffix != '.' + mark:
                    other.unlink()  # the file changed since
            fd = os.open(f'{whole}.{mark}', os.O_WRONLY | os.O_CREAT | os.O_APPEND | os.O_NOFOLLOW, 0o600)
            with os.fdopen(fd, 'ab') as part:
                have = os.fstat(fd).st_size
                if data and offset == have:
                    check(have + len(data) <= size)
                    used = sum(f.stat().st_size for f in self.sending.iterdir())
                    if used + size - have > SENDING or shutil.disk_usage(self.sending).free - (size - have) < SPARE:
                        raise BufferError()
                    part.write(data)
                    have += len(data)
            self._hold_on(reply_id)
            if have == size:
                os.replace(f'{whole}.{mark}', whole)
                with self.lock, self.db:
                    self.db.execute("UPDATE replies SET state='sending' WHERE id=? AND state='pending'", (self.tag(b'reply', reply_id),))
                    self.available.notify_all()
        return {'have': have}

    def attachment(self, reply_id, offset):
        item, state = self._state(reply_id)
        check(state == 'pending' and 'path' in item)
        with bridge.open_plain(item['path'], self.sender) as file:
            size = os.fstat(file.fileno()).st_size
            file.seek(offset)
            piece = file.read(bridge.CHUNK)
        self._hold_on(reply_id)
        return {'size': size}, piece

    def outgoing(self):
        """[(item, path)] of files that a device gets now."""
        with self.lock:
            rows = self.db.execute("SELECT id,frame FROM replies WHERE state='sending' ORDER BY rowid LIMIT 64").fetchall()
        return [(item, self._file(item['reply_id'])) for item in (self._reply(*row) for row in rows)]

    def handed_over(self, item, ok):
        with self.lock, self.db:
            self.db.execute("UPDATE replies SET state=?,frame=CASE WHEN ? THEN NULL ELSE frame END WHERE id=? AND state='sending'",
                            ('done' if ok else 'failed', ok, self.tag(b'reply', item['reply_id'])))
            self.db.execute('DELETE FROM asked WHERE id=?' if ok else 'SELECT ?', (self.tag(b'reply', item['reply_id']),))
        self._file(item['reply_id']).unlink(missing_ok=True)

    def sweep(self):
        """Files nobody waits for any more."""
        with self.files, self.lock:
            rows = self.db.execute("SELECT id,frame FROM replies WHERE state IN ('pending','sending') AND rich=1").fetchall()
            keep = {self._file(self._reply(*row)['reply_id']).name for row in rows}
            for file in self.sending.iterdir():
                if file.stem not in keep:
                    file.unlink()
