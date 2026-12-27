"""Connect another app to SZ Chat: its chats with photos, files, members and reactions, and what the person answers.

README.md, "Write a connector", shows all of it on one page. One Connector per app; its calls may be made from any thread.
OSError (BlockingIOError included) from a call means that the bridge is busy or not running: make the same call again.
ValueError means that it will never be taken as it is.
"""
from __future__ import annotations

import base64
from dataclasses import dataclass, field
import hashlib
import http.client
import io
import json
import mimetypes
import os
import re
from pathlib import Path
import secrets
import sys
import tempfile
import threading
import time
import unicodedata
from urllib.parse import quote as percent, urlsplit

import bridge
import pictures
from bridge import check
from source_api import AppSource

# The last ones are no features of a chat: look here whether needs_you(), link() and AddContact exist, and whether a text may have
# bridge.LONGEST characters instead of 3,000.
FEATURES = bridge.FEATURES + ('needs_you', 'link', 'long_text', 'contact_code', 'late_result', 'add_contact')
ENCODED = 'b64.'


def _wire(own_id):
    """An ID of the app in the letters the bridge allows, and back."""
    check(type(own_id) is str and own_id)
    if bridge.SLUG.fullmatch(own_id) and not own_id.startswith(ENCODED):
        return own_id
    encoded = ENCODED + base64.urlsafe_b64encode(own_id.encode()).decode().rstrip('=')
    check(len(encoded) <= 128)
    return encoded


def _own(wire_id):
    if not wire_id.startswith(ENCODED):
        return wire_id
    data = wire_id[len(ENCODED):]
    return base64.urlsafe_b64decode(data + '=' * (-len(data) % 4)).decode()


def _bytes(picture):
    return picture if type(picture) is bytes else Path(picture).read_bytes()


def _short(text, most):
    """One line of at most `most` characters, or None."""
    text = ' '.join(''.join(c if c.isprintable() else ' ' for c in text or '').split())
    return (text if len(text) <= most else text[:most - 1].rstrip() + '…') or None


def _plain(text, most):
    """One line of at most `most` characters without what steers how text is drawn, or None."""
    steering = '\u061c\u200e\u200f\u202a\u202b\u202c\u202d\u202e\u2066\u2067\u2068\u2069'
    text = ''.join(' ' if unicodedata.category(c) in ('Cc', 'Zl', 'Zp') else c for c in text or ''
                   if c not in steering and unicodedata.category(c) != 'Cs')
    text = ' '.join(text.split())
    return (text if len(text) <= most else text[:most - 1].rstrip() + '…') or None


def _address(url, inner=False):
    """An https address, or a link into the app, in the letters that may travel. None: a card can't have this one."""
    try:
        url = url.strip()
        if inner:
            begin, colon, rest = url.partition(':')
        else:
            parts = urlsplit(url)
            server = parts.netloc if parts.netloc.isascii() else parts.netloc.encode('idna').decode()
            begin, colon, rest = parts.scheme, ':', parts._replace(scheme='', netloc=server.lower()).geturl()
        url = begin.lower() + colon + percent(rest, safe="!#$%&'()*+,-./:;=?@[]_~")
        bridge.validate_card({'kind': 'other', 'title': '-', 'open' if inner else 'url': url})
        return url
    except ValueError:
        return None


@dataclass(frozen=True)
class Card:
    """A link, an article, a mini app, a place or a contact that someone shared. Texts are shortened to what fits. An
    address that a card can't have is left out: see README.md."""
    title: str
    kind: str = 'link'              # link, app, place, contact, record (a saved piece of a chat) or other
    description: str | None = field(default=None, repr=False)
    site: str | None = None         # the name of the site or the mini app; if you have none, what it is ("Mini app")
    url: str | None = field(default=None, repr=False)      # https; an http address shows above the card instead
    open: str | None = field(default=None, repr=False)     # where there is no web address: a link into the app, or only `scheme://` to start it
    picture: object = field(default=None, repr=False)      # bytes or path, made small
    resolve: bool = False           # no address yet, but you can look for it: you get `resolve` when the person wants it


@dataclass(frozen=True)
class Media:
    """A photo, video, voice message or file. `ref` is your own note of where the original is: you get it back when
    someone opens it. Nothing else of the original is needed now. Media.of(path) fills all of this from a file."""
    kind: str                       # photo, video, voice or file
    name: str
    size: int                       # bytes, 0 if unknown
    ref: str = field(repr=False)
    mime: str | None = None
    preview: bytes | None = field(default=None, repr=False)  # JPEG, PNG or WebP up to 12 KB
    width: int | None = None
    height: int | None = None
    duration_ms: int | None = None
    sticker: bool = False           # kind photo: a sticker or an animated picture, shown small; GIF and animated WebP play
    too_big: bool = False           # you will never have it: SZ Chat says so and offers no download
    on_tap: bool = False            # getting the original does something over there, it is played for instance: only when a person asks

    @classmethod
    def of(cls, path, kind=None, *, name=None, ref=None, duration_ms=None, sticker=False):
        name = name or Path(path).name
        mime = mimetypes.guess_type(name)[0]
        kind = kind or {'image': 'photo', 'video': 'video'}.get((mime or '').split('/')[0], 'file')
        preview, size = pictures.small(path, bridge.PREVIEW_MAX) if kind == 'photo' else (None, None)
        width, height = size or (None, None)
        return cls(kind, name, os.stat(path).st_size, ref or str(path), mime, preview, width, height, duration_ms, sticker)


@dataclass(frozen=True)
class Coming:
    """In place of `media`: a picture that you don't have yet. Publish the message again with update=True and the media
    once you do, or with failed=True when you give up. SZ Chat stops waiting by itself after a while."""
    kind: str                       # photo, video or sticker
    width: int | None = None
    height: int | None = None
    failed: bool = False


@dataclass(frozen=True)
class Member:
    id: str
    name: str
    picture: object = field(default=None, repr=False)  # bytes or path
    me: bool = False
    username: str | None = None     # as the person could show it, up to 64 characters
    phone: str | None = None        # as one could dial it, up to 32
    chat: str | None = None         # thread_id of the chat of two with them
    start: bool = False             # only for contacts(): no chat yet, and you can open one


@dataclass(frozen=True)
class AddContact:
    """For icon(): the person can look somebody up in your app and ask them to become a contact. You get `find` and `add`."""
    by: tuple = ('username',)       # username, phone
    labels: dict = field(default_factory=dict)  # what your app calls it: {'username': 'Demo ID'}, up to 40 characters
    asks: bool = False              # the other one has to accept first
    greeting: int | None = None     # words to go with it, up to so many characters (200 at most). None: your app has none
    own_greeting: bool = False      # without a greeting your app sends one of its own
    remark: int | None = None       # a name of the person's own for them, up to so many characters (64 at most)


@dataclass(frozen=True)
class Found:
    """Who a search found. `id`: the same for the same person each time. You get it back with `add` in a.message_id."""
    id: str
    name: str
    line: str | None = None         # what else your app shows about them, such as the region
    picture: object = field(default=None, repr=False)
    contact: object = None          # is one already: their ID in contacts(), or True if you don't know it
    chat: str | None = None         # thread_id of the chat of two with them
    me: bool = False                # it is the person themself
    message: bool = False           # one can write to them without adding


@dataclass(frozen=True)
class Action:
    """What the person did in SZ Chat. The IDs are yours, as you published them."""
    kind: str                       # message, react, recall, edit, read, fetch, resolve, load, accept, decline, start, typing, find or add
    thread_id: str
    message_id: str | None          # the message it is about: quoted, reacted to, recalled, edited, read up to, fetched. start: the contact. add: Found.id
    reply_id: str                   # unique, the same when it comes again: use it as idempotency key
    text: str = field(repr=False)
    again: bool = False             # you got it before, and did not finish it: see whether it went out already
    media: Media | None = None      # message: a file to get with save(). fetch: what you published, with your `ref`
    mentions: tuple = ()            # member IDs
    emoji: str | None = None
    on: bool = True                 # react: False takes it back. typing: they write there now (text is 'text' or 'voice'), or have stopped
    part: str = 'original'          # fetch: original or preview
    event_id: str = ''              # what publish() returned for that message
    timestamp_ms: int = 0
    by: str | None = None           # find: username or phone. `text` is what the person typed
    country: str | None = field(default=None, repr=False)  # find by phone: the country's digits, such as 49
    remark: str = field(default='', repr=False)  # add: the person's own name for them. `text` is the greeting


class Connector(AppSource):
    @classmethod
    def open(cls, base):
        """For the folder that run.py uses with --base."""
        base = Path(base).expanduser()
        about = json.loads((base / 'connection.json').read_text())
        return cls(bridge.read_key(base / 'key'), about['source'], about['name'], about.get('port', bridge.PORT))

    def __init__(self, key, source, app_name, port=bridge.PORT):
        super().__init__(key, source, app_name, port)
        self._sent_pictures, self._held, self._guard = set(), {}, threading.Lock()
        self._session = secrets.token_hex(16)

    # Out

    def event_id(self, thread_id, message_id):
        """The ID that publish() returns for this message."""
        return hashlib.sha256(bridge.encode([self._source, thread_id, message_id])).hexdigest()

    def _frame(self, **fields):
        frame = {k: v for k, v in dict(fields, source=self._source).items() if v is not None and v is not False}
        if fields.get('coming') is False:
            frame['coming'] = None
        if fields.get('notice') is False and 'update' in frame:
            frame['notice'] = False
        check(frame.get('thread_id') != bridge.CONTACTS)
        frame.setdefault('timestamp_ms', bridge.now())
        bridge.validate(frame, self._source, longest=bridge.LONGEST)
        try:
            bridge.post(self._port, self._key, frame)
        except ValueError:  # a bridge from before these, still running
            older = {k: v for k, v in frame.items() if k not in ('translation', 'person', 'card', 'scheme', 'contact_code', 'add_contact', 'removed', 'coming', 'reaction_choices', 'for_older', 'partial', 'forget', 'expires_s')}
            if {'load', 'contact', 'typing', 'format', 'hide'} & set(frame.get('features', ())):
                older['features'] = [feature for feature in frame['features'] if feature not in ('load', 'contact', 'typing', 'format', 'hide')]
            if 'sticker' in frame.get('media', {}):
                older['media'] = {k: v for k, v in frame['media'].items() if k != 'sticker'}
            if older == frame:
                raise
            bridge.post(self._port, self._key, older)

    def publish(self, thread_id, message_id, *, thread, sender, text='', sender_id=None, media=None, card=None, older=None, quote=None,
                mentions=(), mentions_me=False, notice=None, from_me=False, group=False, can_reply=False,
                history=False, update=False, edited=False, reply_id=None, message_timestamp_ms=None, coming=None, for_older=False, partial=False,
                expires=None, expires_at_ms=None, forget=False, translation=None):
        """older: with a card and no text, what apps that know no cards show in place of its title ("🧧 Red packet").
        media with a card: a photo that is the card's picture, if you have more than Card.picture.
        translation: {'language': 'en', 'text': '…'}, if your app has one by itself; text is always the original. The language is that of
        the translation. Later: the same message again with update=True. New words without one end it.
        notice: about the chat, not by a person. False with an update: it was one by mistake, and is a message of `sender`.
        partial: text is only the beginning. Publish the message again with update=True and the whole text once you have it.
        for_older: only for devices that know nothing of needs_you().
        expires: it disappears so many seconds after it was read. expires_at_ms: when, once that is known; the earliest counts.
        See can_expire() first. forget: the words stay in no profile on this computer once a device has them.
        coming: a Coming, while the picture is still on its way; text is then only what the person wrote with it. False with an update: none will come, only the text."""
        check(type(message_id) is str and message_id and (text or media or card or coming))
        check(type(for_older) is bool and type(partial) is bool and not (partial and not text))
        check(type(forget) is bool and (expires is not None or expires_at_ms is None))
        check(not coming or not (media or card))
        described, worded = media and self._media(thread_id, message_id, media), False
        about = card and self._card(card)
        if card:
            # An address that a card can't have is in the words, for all apps.
            left = '' if 'url' in about else ''.join(c for c in card.url or '' if c.isprintable() and not c.isspace())
            left = left if re.match('https?://.', left) and len(left) <= 2048 else ''
            if text:
                text += f'\n{left}' if left and left not in text else ''
            else:  # for apps that know no cards
                text = '\n'.join(filter(None, (_short(older, 200) or about['title'], about.get('url') or left)))
                about['caption'] = left or False
            if media:
                check(media.kind == 'photo' and not media.sticker)
                about = {k: v for k, v in about.items() if k not in ('id', 'preview')}
            elif 'id' in about:
                described = self._beside(about)
        elif media and not text:
            text = media.name if media.kind == 'file' else 'Sticker' if media.sticker else bridge.MEDIA[media.kind]
            described['caption'] = False
        elif coming and not text:
            text, worded = 'Sticker' if coming.kind == 'sticker' else bridge.MEDIA[coming.kind], True
        if quote is not None:
            quote = {'event_id': self.event_id(thread_id, quote)} if type(quote) is str else dict(quote)
        for flag in (mentions_me, notice or False, from_me, group, can_reply, history, update, edited):
            check(type(flag) is bool)
        self._frame(
            app_name=self._name, thread_id=thread_id, event_id=self.event_id(thread_id, message_id), origin=message_id,
            thread=thread, sender=sender, text=text, sender_id=sender_id and _wire(sender_id), media=described, card=about, quote=quote,
            mentions=[{'id': _wire(i)} for i in mentions] or None, mentions_me=mentions_me, notice=notice, from_me=from_me,
            group=group, can_reply=can_reply, history=history, update=update or edited, edited=edited, reply_id=reply_id,
            rev=self._tick() if update or edited else None, message_timestamp_ms=message_timestamp_ms, for_older=for_older, partial=partial, forget=forget, translation=translation,
            expires=None if expires is None else {'after_s': expires, **({'at_ms': expires_at_ms} if expires_at_ms else {})},
            **({} if coming is None else {'coming': coming and dict(self._coming(coming), **({'caption': False} if worded else {}))}))
        return self.event_id(thread_id, message_id)

    @staticmethod
    def _coming(coming):
        found = dict(kind=coming.kind, state='failed' if coming.failed else None, width=coming.width, height=coming.height)
        return {k: v for k, v in found.items() if v}

    def _media(self, thread_id, message_id, media):
        described = dict(id=hashlib.sha256(bridge.encode([self._source, thread_id, message_id, media.ref, media.size])).hexdigest()[:32],
                         kind=media.kind, name=media.name, size=media.size, ref=media.ref)
        described.update((k, getattr(media, k)) for k in ('mime', 'width', 'height', 'duration_ms') if getattr(media, k) is not None)
        if media.preview:
            described['preview'] = base64.b64encode(media.preview).decode()
        if media.sticker:
            described['sticker'] = True
        if media.too_big:
            described['too_big'] = True
        if media.on_tap:  # earlier apps get photos and voice messages by themselves, up to 10 MB
            described.update(on_tap=True, size=max(media.size, 10_000_001))
        return described

    def _card(self, card):
        title = _short(card.title, 200) or _short(card.site, 80) or 'Link'
        preview = card.picture and self._small(card.picture)
        found = dict(kind=card.kind, title=title, description=_short(card.description, 500), site=_short(card.site, 80),
                     url=card.url and _address(card.url), open=card.open and _address(card.open, inner=True), resolve=card.resolve,
                     id=preview and hashlib.sha256(self._source.encode() + b'\0' + preview).hexdigest()[:32],
                     preview=preview and base64.b64encode(preview).decode())
        return {k: v for k, v in found.items() if v}

    @staticmethod
    def _beside(card):
        """The picture of a card as a photo beside it: apps that know no cards show that, the others the card."""
        data, name = card.pop('preview'), card.pop('id')
        raw = base64.b64decode(data)
        kind = 'png' if raw.startswith(b'\x89PNG') else 'webp' if raw.startswith(b'RIFF') else 'jpg'
        return dict(id=name, kind='photo', name=f'picture.{kind}', size=len(raw), ref=bridge.SMALL, preview=data)

    def _small(self, picture):
        """The picture of a card, or None: the card goes without."""
        try:
            data = _bytes(picture)
            with tempfile.NamedTemporaryFile() as file:
                file.write(data)
                file.flush()
                return pictures.small(file.name, bridge.PREVIEW_MAX)[0]
        except OSError:
            return None

    def needs_you(self, id, *, title, text, text_desktop=None, open=None, chat=None):
        """The app can't go on without the person: signed out over there, or something to confirm. They get a notification and
        find it at the top of their chats until needs_you_done(id). A new request has a new id and replaces the last one; the
        same id again changes the words. Reminders come by themselves.
        text_desktop: the words on a computer, where no app can be opened. open: the scheme of the app on their phone and
        nothing more ("example://"). chat: instead of open, a chat of yours that has more; its messages
        make no notification of their own meanwhile, so say this first and publish them after it. Neither: only the words count.
        Each tap gives you one `needs_you_tap` with the id in a.message_id: ask over there again if the last request has run out.
        False: the bridge that runs now doesn't know this yet."""
        return self._need(event_id=id, title=title, text=text, text_desktop=text_desktop, open=open, thread_id=chat)

    def needs_you_done(self, id):
        """It is done, or no longer wanted: it goes everywhere. Say it after a restart too if nothing is open."""
        return self._need(event_id=id, done=True)

    def link(self, state, since=None, checked=None):
        """Whether messages come in from the app: `ok`, `starting` (also while it tries again) or `down`. Say it at every
        change, and `ok` and `starting` again about once a minute: `ok` counts as down after five minutes without a word,
        `starting` after two minutes in which nothing else came from you either. since: with `down`, when the last look
        worked. checked: with `ok`, when you last really looked over there; leave it out if you didn't. Both in ms. Waiting for the person is needs_you().
        False: the bridge that runs now doesn't know this yet."""
        try:
            self._frame(kind='link', event_id='link', state=state, since_ms=since, checked_ms=checked)
        except ValueError:
            frame = dict(kind='link', source=self._source, event_id='link', timestamp_ms=bridge.now(), state=state, since_ms=since, checked_ms=checked)
            bridge.validate({k: v for k, v in frame.items() if v is not None}, self._source)  # raises if it is you
            return False
        return True

    def typing(self, thread_id, what='text', name=None):
        """Somebody writes in this chat now: `text`, `voice` while they record, `none` when they stop. Say it again every few
        seconds while it goes on; after twelve without a word it is over, and also once their message is there. name: who, in
        a group. False: the bridge that runs now doesn't know this yet."""
        try:
            self._frame(kind='typing', event_id='typing', thread_id=thread_id, what=what, name=name)
        except ValueError:
            frame = dict(kind='typing', source=self._source, event_id='typing', thread_id=thread_id, what=what, timestamp_ms=bridge.now(), **({'name': name} if name else {}))
            bridge.validate(frame, self._source)  # raises if it is you
            return False
        return True

    def _need(self, **fields):
        try:
            self._frame(kind='needs_you', app_name=self._name, rev=self._tick(), **fields)
        except ValueError:
            frame = {k: v for k, v in dict(fields, kind='needs_you', app_name=self._name, rev=1, source=self._source, timestamp_ms=bridge.now()).items() if v is not None}
            bridge.validate(frame, self._source)  # raises if it is you
            return False
        return True

    def recall(self, thread_id, message_id, history=False):
        """Someone took this message back. history: long ago, found during an import."""
        check(type(history) is bool)
        self._frame(kind='recall', thread_id=thread_id, event_id=self.event_id(thread_id, message_id), rev=self._tick(),
                    history=history)

    def remove(self, thread_id, message_id):
        """This message was your mistake, stored twice for instance: it goes without a trace and without a notification.
        Not for what a person took back, that is recall(). Apps from before this show it as taken back."""
        self._frame(kind='recall', thread_id=thread_id, event_id=self.event_id(thread_id, message_id), rev=self._tick(), removed=True)

    def reactions(self, thread_id, message_id, reactions):
        """All reactions to a message now: {'👍': ['ada', 'bo']} with member IDs, or a number where nobody knows whose."""
        listed = [dict(emoji=e, count=by) if type(by) is int else dict(emoji=e, count=len(by), by=[{'id': _wire(i)} for i in by[:100]])
                  for e, by in reactions.items() if by]
        self._frame(kind='reactions', thread_id=thread_id, event_id=self.event_id(thread_id, message_id),
                    rev=self._tick(), reactions=listed)

    def thread(self, thread_id, *, title, group=False, can_reply=False, features=(), picture=None, member_count=None,
               username=None, phone=None, details=(), reaction_choices=None, expires=None):
        """A chat, or what changed about it. features: what the person can do there besides text, of FEATURES.
        username, phone: of the other person in a chat of two. details: what else your app shows about them, in its order,
        up to 12 pairs [('Region', 'Lisbon')]. All three count anew with every call.
        reaction_choices: the emoji one may react with, up to 100, or 'any'. None: the usual six.
        expires: what is written in it disappears so many seconds after it was read; None or 0: it stays."""
        eid = hashlib.sha256(bridge.encode([self._source, thread_id])).hexdigest()
        check(type(group) is bool and type(can_reply) is bool)
        lines = [dict(label=_plain(label, 40), value=_plain(value, 500)) for label, value in details]
        lines = [about for about in lines if about['label'] and about['value']]
        self._frame(kind='thread', app_name=self._name, thread_id=thread_id, event_id=eid, thread=title, group=group,
                    can_reply=can_reply, features=sorted(features) or None, picture=self._picture(picture),
                    member_count=member_count, timestamp_ms=self._tick(),
                    person={k: v for k, v in (('username', username), ('phone', phone), ('details', lines)) if v} or None,
                    reaction_choices=reaction_choices if reaction_choices in (None, 'any') else list(reaction_choices), expires_s=expires or None)
        return eid

    def read(self, thread_id, message_id):
        """The person read this chat in the app itself, up to this message: then it is read here too."""
        self._frame(kind='read', thread_id=thread_id, event_id=self.event_id(thread_id, message_id), rev=self._tick())

    def can_expire(self):
        """Whether every connected device takes away a message at its end. Until then publish in its place that there is one,
        without its words: a device that can't gets nothing of a message with `expires`."""
        try:
            answer = self._call('/v1/devices', bridge.seal(self._key, dict(source=self._source, timestamp_ms=bridge.now())))
        except ValueError:  # a bridge from before this, still running
            return False
        return 'expires' in (answer or {}).get('can', ())

    def members(self, thread_id, members, *, complete=True, left=()):
        """Who is in a chat. Whoever is missing from a complete list has left; with complete=False only `left` have."""
        check(thread_id != bridge.CONTACTS)
        self._people(thread_id, members, complete, left)

    def contacts(self, members, *, complete=True, left=()):
        """The app's whole contact list, up to 5,000, also those you have no chat with. Give it as often as you like: only what
        is new travels. An ID stays the same while they are a contact, and is that of a member of a group only if you are sure.
        With Member(start=True) you get `start` when somebody wants to write to them: publish a thread() without messages,
        give the contact again with `chat`, then finish. Tell nobody before the first message."""
        self._people(bridge.CONTACTS, members, complete, left)

    def _people(self, thread_id, members, complete, left):
        listed = [{k: v for k, v in dict(id=_wire(m.id), name=m.name, picture=self._picture(m.picture), me=m.me,
                                               username=m.username, phone=m.phone, chat=m.chat, start=m.start).items() if v}
                  for m in members]
        bridge.people(listed, 5000, optional=bridge.CONTACT if thread_id == bridge.CONTACTS else bridge.MEMBER)
        fields = dict(thread_id=thread_id, complete=complete, left=[_wire(i) for i in left])
        try:
            self._binary('/v1/members', dict(fields, members=listed))
        except ValueError:  # a bridge from before these fields, still running
            older = [{k: v for k, v in m.items() if k not in ('username', 'phone', 'chat', 'start')} for m in listed]
            if older == listed:
                raise
            self._binary('/v1/members', dict(fields, members=older))

    def icon(self, picture, scheme=None, contact_code=None, add_contact=None):
        """The app's own icon. scheme: how links into the app begin, without the colon, if cards have an `open`.
        contact_code: the text inside the QR code by which others add this person over there, up to 500 bytes. The apps draw it.
        add_contact: an AddContact, if your app can add people by a username or a phone number.
        The last call says it all: call again with everything when one of them changes, also with the same picture. Without
        contact_code there is none any more, so keep the last one for the times you can't read it. Whoever has it can add the
        person: never in a log."""
        data = _bytes(picture)
        adds = add_contact and {k: v for k, v in dict(by=list(add_contact.by), labels=add_contact.labels, asks=add_contact.asks, greeting=add_contact.greeting,
                                                      own_greeting=add_contact.own_greeting, remark=add_contact.remark).items() if v}
        self._frame(kind='app', app_name=self._name, event_id='icon', icon=base64.b64encode(data).decode(), scheme=scheme,
                    contact_code=contact_code, add_contact=adds)

    def request(self, request_id, *, name, text='', picture=None, state='waiting', can_decline=False, thread_id=None):
        """Someone asks to become a contact, or what became of it: accepted (with the chat it opened), declined or expired."""
        self._frame(kind='request', app_name=self._name, event_id=_wire(request_id), name=name, text=text, state=state,
                    picture=self._picture(picture), can_decline=can_decline, thread_id=thread_id, rev=self._tick())

    def contact_request(self, request_id, state, *, contact=None, thread_id=None):
        """What became of an `add` that you finished as sent. request_id: its a.reply_id. accepted (give contacts() and a thread() without
        messages first, and say here which ones they are), declined (only if your app says so to the person as well) or expired."""
        self._frame(kind='contact_request', event_id=request_id, state=state, contact=contact and _wire(contact), thread_id=thread_id)

    def _picture(self, picture):
        if not picture:
            return None
        try:
            data = _bytes(picture)
            if len(data) > bridge.PICTURE_MAX or not bridge.is_image(data):
                with tempfile.NamedTemporaryFile() as file:
                    file.write(data)
                    file.flush()
                    data = pictures.small(file.name, bridge.PICTURE_MAX, 640)[0]
        except OSError:  # not the bridge: the same call would fail for ever
            return None
        if not data:
            return None  # goes without
        image = hashlib.sha256(data).hexdigest()[:32]
        if image not in self._sent_pictures:
            self._binary('/v1/pictures', {'id': image}, data)
            self._sent_pictures.add(image)
        return image

    def _binary(self, path, fields, data=b''):
        return self._call(path, bridge.seal_binary(self._key, dict(fields, source=self._source, timestamp_ms=bridge.now()), data))

    def _call(self, path, frame):
        """The opened answer, or None. BlockingIOError: later. ValueError: no."""
        conn = http.client.HTTPConnection(bridge.HOST, self._port, timeout=30)
        try:
            conn.request('POST', path, frame, {'Content-Type': 'application/octet-stream'})
            response = conn.getresponse()
            data = response.read(bridge.CHUNK + bridge.LIMIT + 1)
        except http.client.HTTPException as problem:
            raise ConnectionError(type(problem).__name__) from None
        finally:
            conn.close()
        if response.status == 503:
            raise BlockingIOError('The bridge is busy. Try again.')
        check(response.status in (200, 204))
        if response.status == 204:
            return None
        try:
            return bridge.open_binary(self._key, data) if data[:4] == bridge.BINARY else bridge.unpack(self._key, data)
        except bridge.InvalidTag:
            raise ValueError('Invalid bridge response') from None

    def _patiently(self, call, *args):
        """For the pieces of a file: a bridge that restarts or has no room now gets a minute."""
        end, wait = time.monotonic() + 60, 0.5
        while True:
            try:
                return call(*args)
            except (BlockingIOError, ConnectionError, TimeoutError):
                if time.monotonic() > end:
                    raise
                time.sleep(wait)
                wait = min(wait * 2, 10)

    # Back

    def next_action(self):
        """Waits up to 14 seconds. Another one of the same chat only comes once this one is finished; other chats go on."""
        poll = secrets.token_hex(16)
        with self._guard:
            holding = list(self._held)[:256]
        asked = dict(source=self._source, poll_id=poll, rich=True, holding=holding)
        try:
            data = self._call('/v1/replies', bridge.seal(self._key, dict(asked, timestamp_ms=bridge.now(), session=self._session)))
        except ValueError:  # a bridge from before `session`, still running
            data = self._call('/v1/replies', bridge.seal(self._key, dict(asked, timestamp_ms=bridge.now())))
        if data is None:
            return None
        check(data.get('poll_id') == poll and data.get('source') == self._source)
        bridge.token(data['reply_id'])
        media, kind = data.get('media'), data.get('action', 'message')
        if media:
            media = Media(**{'ref': '', **{k: v for k, v in media.items() if k in Media.__dataclass_fields__}})
        about = data['event_id'] if kind == 'needs_you_tap' else _own(data['event_id']) if kind in ('accept', 'decline', 'start') else _own(data['message_id']) if kind == 'add' else data.get('message_id')
        action = Action(kind, data['thread_id'], about, data['reply_id'], data['text'], data.get('again', False), media,
                        tuple(_own(m['id']) for m in data.get('mentions', [])), data.get('emoji'), data.get('on', True),
                        data.get('part', 'original'), data.get('quote', {}).get('event_id', '') if kind == 'message' else data['event_id'],
                        data['timestamp_ms'], data.get('by'), data.get('country'), data.get('remark', ''))
        if kind == 'typing':
            return action  # nothing to finish
        with self._guard:
            self._held[action.reply_id] = action
        return action

    def finish(self, action, status='sent', message_id=None):
        """sent, submitted (handed over, not confirmed), failed, expired, or gone for a file or an address that can't be had.
        After submitted you can call it once more, with sent or failed, as soon as you know (`late_result` in FEATURES).
        message_id: the ID the app gave to the message, so that you can publish it like any other."""
        if not isinstance(action, Action):
            return super().finish(action, status)
        if action.kind == 'typing':
            return
        if action.kind == 'find':  # without an answer
            return self.not_found(action, 'failed')
        fields = dict(source=self._source, timestamp_ms=bridge.now(), reply_id=action.reply_id, status=status)
        if message_id:
            fields['message'] = dict(thread_id=action.thread_id, event_id=self.event_id(action.thread_id, message_id), origin=message_id)
        self._call('/v1/results', bridge.seal(self._key, fields))
        self._release(action)

    def found(self, action, person):
        """Answers a `find` with the one person it found, a Found. More than one, or not sure who: not_found(). Keep what you need for the
        `add` in memory, ten minutes at most: no number, username or name in a log or a file."""
        about = dict(id=_wire(person.id), name=_plain(person.name, 200), line=_plain(person.line, 200), picture=self._picture(person.picture),
                     contact=person.contact if person.contact in (None, False, True) else _wire(person.contact), chat=person.chat, me=person.me, message=person.message)
        self._answer(action, {'is': 'person', 'person': {k: v for k, v in about.items() if v}})

    def not_found(self, action, why='none', *, until=None, words=None):
        """Answers a `find`: `none` (whatever the reason: the apps say that nobody was found, not that there is no such account),
        `later` (too often; until: from when again, in ms), `needs_you` (say needs_you() first), `refused` (not this way, or
        not in words that fit; words: your app's own) or `failed`."""
        self._answer(action, dict({'is': why}, **{k: v for k, v in (('until_ms', until), ('words', _plain(words, 500))) if v}))

    def _answer(self, action, found):
        self._call('/v1/results', bridge.seal(self._key, dict(source=self._source, timestamp_ms=bridge.now(), reply_id=action.reply_id, found=found)))
        self._release(action)

    def added(self, action, what='sent', *, until=None, words=None, contact=None, thread_id=None):
        """Answers an `add`. You get each only once, so send at most once. sent: they have to accept, tell the rest with contact_request().
        added: a contact now. Nothing was sent: contact (was one already), later (until), needs_you, changed (another name or picture than
        before: look again right before you send), refused (words), waiting (asked before). unsure: it may have gone out; you can say
        `sent` or `added` later, once you know. No answer counts as unsure."""
        status = {'sent': 'sent', 'added': 'sent', 'contact': 'gone', 'refused': 'gone', 'waiting': 'gone', 'unsure': 'submitted'}.get(what, 'failed')
        add = dict({'is': what}, **{k: v for k, v in (('until_ms', until), ('words', _plain(words, 500)), ('contact', contact and _wire(contact)), ('thread_id', thread_id)) if v})
        self._call('/v1/results', bridge.seal(self._key, dict(source=self._source, timestamp_ms=bridge.now(), reply_id=action.reply_id, status=status, add=add)))
        self._release(action)

    def later(self, action):
        """Not now, and nothing of it was done: the same action comes again within 90 seconds, for up to 24 hours. Until then
        it waits with a clock, and what the person wrote after it in that chat waits behind it. While you are signed out over
        there this is the answer to every message."""
        if action.kind == 'find':
            return self.not_found(action, 'later')
        if action.kind == 'add':
            return self.added(action, 'later')
        self._release(action)
        if action.kind == 'typing':
            return
        try:
            self._call('/v1/results', bridge.seal(self._key, dict(source=self._source, timestamp_ms=bridge.now(), reply_id=action.reply_id, status='later')))
        except (ValueError, OSError):  # a bridge from before this: it comes again too, marked `again`
            pass

    def _release(self, action):
        with self._guard:
            self._held.pop(action.reply_id, None)

    def save(self, action, folder):
        """Gets the file of a message into `folder` and returns its path. Goes on where it stopped."""
        name = ''.join(c for c in action.media.name.replace('/', '_').replace('\\', '_') if c.isprintable()).lstrip('.')[-120:] or 'file'
        path = Path(folder) / f'{action.reply_id[:12]}-{name}'
        part = path.with_name(path.name + '.part')
        if path.is_file():
            return path
        with os.fdopen(os.open(part, os.O_WRONLY | os.O_CREAT | os.O_APPEND | os.O_NOFOLLOW, 0o600), 'ab') as out:
            while True:
                at = os.fstat(out.fileno()).st_size
                fields, data = self._patiently(lambda: self._call('/v1/attachments', bridge.seal(self._key, dict(
                    source=self._source, timestamp_ms=bridge.now(), reply_id=action.reply_id, offset=at))))
                out.write(data)
                out.flush()
                if at + len(data) >= fields['size']:
                    break
                check(data)
        os.replace(part, path)
        return path

    def give(self, action, file, root=None):
        """Answers a `fetch` with a path, bytes or an open file. Goes on where it stopped, and finishes the action.
        A path must not go through a link; with `root` it must also be inside that folder."""
        if isinstance(file, (str, os.PathLike)):
            with bridge.open_plain(file, root) as opened:
                return self.give(action, opened)
        if type(file) is bytes:
            file = io.BytesIO(file)
        size = file.seek(0, io.SEEK_END)
        check(size <= bridge.FILE_MAX)
        changed = os.fstat(file.fileno()).st_mtime_ns if hasattr(file, 'name') else 0
        fields = dict(reply_id=action.reply_id, size=size, mark=hashlib.sha256(f'{size} {changed}'.encode()).hexdigest()[:32])
        have = self._patiently(self._binary, '/v1/files', dict(fields, offset=0))['have']
        while have < size:
            file.seek(have)
            data = file.read(min(bridge.CHUNK, size - have))
            check(data)
            have = self._patiently(self._binary, '/v1/files', dict(fields, offset=have), data)['have']
        self._release(action)

    def serve(self, handle, workers=16):
        """Calls handle(action) for everything the person does, chats side by side, for ever. If handle() returns without
        finish(), give() or later(), the action is finished as sent, a `fetch`, `resolve` or `load` as gone. If it fails with
        an error, as failed. A `find` without an answer is failed, an `add` unsure."""
        free = threading.Semaphore(workers)

        def work(action):
            try:
                status = 'gone' if action.kind in ('fetch', 'resolve', 'load') else 'submitted' if action.kind == 'add' else 'sent'
                try:
                    handle(action)
                except Exception as problem:  # its kind, never its words: they may hold a message
                    print(f'{action.kind} failed: {type(problem).__name__}', file=sys.stderr, flush=True)
                    status = 'gone' if isinstance(problem, FileNotFoundError) and action.kind == 'fetch' else 'submitted' if action.kind == 'add' else 'failed'
                wait = 1
                while action.reply_id in self._held:
                    try:
                        self.finish(action, status)
                    except ValueError:
                        self._release(action)  # it was finished, or too old
                    except OSError:
                        time.sleep(wait)
                        wait = min(wait * 2, 30)
            finally:
                free.release()

        wait = 1
        while True:
            free.acquire()
            try:
                action = self.next_action()
                wait = 1
            except OSError:
                action = None
                time.sleep(wait)
                wait = min(wait * 2, 30)
            except BaseException:
                free.release()
                raise
            if action:
                threading.Thread(target=work, args=(action,), daemon=True).start()
            else:
                free.release()
