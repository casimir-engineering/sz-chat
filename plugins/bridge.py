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
import signal
import socket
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
BINARY = b"SZB1"          # a frame with bytes: a piece of a file, a picture, a long list
HOST, PORT, PATH = '127.0.0.1', 38473, '/v1/events'
LIMIT = 524288
TRANSLATED = 16000       # a translation of one message, which often is longer than the message
TEXT, LONGEST = 3000, 100000     # one message in SZ Chat; what a source may give, which run.py passes on as several
CHUNK = 1048576          # of a file
FILE_MAX = 2 * 1024**3
PREVIEW_MAX, PICTURE_MAX, ICON_MAX = 12288, 65536, 16384
DAY = 86400000
STAY = 31536000          # seconds: the longest time a message that disappears may have
SLUG = re.compile(r'[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}')
LANGUAGE = re.compile(r'[a-z]{2,3}(-[A-Za-z0-9]{2,8}){0,3}')
FIELDS = {'source','event_id','thread_id','thread','sender','text','timestamp_ms'}
FLAGS = ('can_reply','from_me','history','group','update','mentions_me','notice','edited','recalled','removed','for_older','partial')
RICH = {'origin','sender_id','media','coming','card','quote','mentions','expires','forget','translation'}
RECORD = {'kind','source','event_id','timestamp_ms'}
KINDS = {  # besides RECORD: required, optional
    'thread': ({'thread_id','thread'}, {'app_name','group','can_reply','features','picture','member_count','person','reaction_choices','expires_s'}),
    'reactions': ({'thread_id','rev','reactions'}, set()),
    'recall': ({'thread_id','rev'}, {'history','removed'}),
    'read': ({'thread_id','rev'}, set()),  # everything up to this message was read over there
    'members': ({'thread_id','members'}, set()),
    'app': ({'app_name','icon'}, {'scheme','contact_code','add_contact'}),
    # What became of a request that the person sent. The source says the state, the bridge the rest.
    'contact_request': ({'state'}, {'rev','app_name','name','picture','contact','thread_id','alert'}),
    # The app can't go on without the person: signed out over there, or something to confirm on their phone.
    'needs_you': ({'app_name','rev'}, {'done','title','text','text_desktop','open','thread_id','since_ms','reminder','alert'}),
    # Whether messages come in over there. Never kept: only the newest counts, and only while it is new.
    'link': ({'state'}, {'since_ms','checked_ms'}),
    'typing': ({'thread_id','what'}, {'name'}),  # somebody writes there now. Kept by nobody
    'request': ({'app_name','name','text','state','rev'}, {'picture','can_decline','thread_id'})}
# What the person can do in a chat, besides text.
FEATURES = ('photo','file','voice','quote','mention','react','recall','edit','read','load','contact','typing','format','hide')
MEDIA = {'photo': 'Photo', 'video': 'Video', 'voice': 'Voice message', 'file': 'File'}
COMING = ('photo','video','sticker')
SMALL = 'card'             # the `ref` of a card's picture that is only here: the source is never asked for it
CARDS = ('link','app','place','contact','record','other')
ADDRESS_MAX = 2048
# Schemes that an app may not call its own: they belong to the system, the web or a kind of app. As in PROTOCOL.md.
NEVER = (
    'about addressbook afp aim applescript bitcoin blob callto calshow cid content data dav davs dict ed2k '
    'ethereum facetime feed file filesystem ftp ftps geo git help http https im intent itms jar javascript '
    'ldap ldaps lightning magnet mailto maps market message mms mmsto nfs openvpn otpauth package prefs rdp '
    'resource rtsp shortcuts sip sips smb sms smsto ssh svn szchat szfriends tel telnet telprompt upi '
    'vbscript view-source vnc webcal wifi wireguard workflow ws wss xmpp ymsgr').split()
FAMILIES = ('android', 'app-', 'chrome', 'com.apple', 'edge', 'facetime-', 'itms-', 'macappstore', 'moz-', 'ms-', 'otpauth-', 'safari-', 'x-')
PLAIN = {'source','reply_id','event_id','thread_id','timestamp_ms','text'}
REPLY_LEASE = 90000
LATER = 20000             # and one that the source gave back untouched comes again after this
REPLY_AGE = 86400000     # an answer waits this long for its source, as in any chat app
GOES_ON, FILE_GOES_ON = 30000, 600000  # after so long without a result the next answer of that chat is given out, too: never past a file on its way


def now():
    return time.time_ns() // 1000000


def check(ok):
    if not ok:
        raise ValueError('Invalid event or configuration')


def line(text, longest, *, several=False):
    check(type(text) is str and text.strip() and len(text) <= longest)
    check(not any(unicodedata.category(c) in ('Cc','Cs','Zl','Zp') and
                  not (several and c in '\n\r\t') or
                  c in '\u202a\u202b\u202c\u202d\u202e\u2066\u2067\u2068\u2069' for c in text))


def number(value, low, high):
    check(type(value) is int and low <= value <= high)


def slug(value):
    check(type(value) is str and SLUG.fullmatch(value))


def token(value):
    check(type(value) is str and re.fullmatch('[0-9a-f]{32}', value))


def shape(value, required, optional=()):
    check(type(value) is dict and set(required) <= set(value) <= {*required, *optional})


def is_image(data):
    return data[:3] == b'\xff\xd8\xff' or data[:8] == b'\x89PNG\r\n\x1a\n' or (data[:4], data[8:12]) == (b'RIFF', b'WEBP')


def image(text, largest):
    check(type(text) is str and len(text) <= largest * 4 // 3 + 4)
    data = base64.b64decode(text, validate=True)
    check(len(data) <= largest and is_image(data))


MEMBER = ('name','picture','me','username','phone','chat')
CONTACTS = 'contacts'  # members of this are the app's own contact list. No chat has this ID.
CONTACT = ('name','picture','username','phone','chat','start')


def contact(about):
    """What a person is known by in the app, as they could show or dial it."""
    if 'username' in about:
        line(about['username'], 64)
    if 'phone' in about:
        line(about['phone'], 32)


def details(lines):
    """What else the app shows about a person, each with a name of its own."""
    check(type(lines) is list and 0 < len(lines) <= 12)
    for about in lines:
        shape(about, {'label','value'})
        line(about['label'], 40)
        line(about['value'], 500)


def validate_coming(coming):
    """A picture that is not here yet, or never will be. None: there is none to come any more."""
    if coming is None:
        return
    shape(coming, {'kind'}, {'state','width','height','caption'})
    check(coming['kind'] in COMING and coming.get('state', 'waiting') in ('waiting','failed'))
    check(coming.get('caption', False) is False)
    for side in ('width','height'):
        if side in coming:
            number(coming[side], 1, 100000)


def people(items, most, *, optional=('name',)):
    check(type(items) is list and len(items) <= most)
    for item in items:
        shape(item, {'id'}, optional)
        slug(item['id'])
        if 'name' in item:
            line(item['name'], 120)
        if 'picture' in item:
            token(item['picture'])
        contact(item)
        if 'chat' in item:
            slug(item['chat'])
        check(all(item.get(flag, True) is True for flag in ('me', 'left', 'start')))


def validate_media(media):
    shape(media, {'id','kind','name','size'}, {'mime','width','height','duration_ms','preview','has_preview','caption','ref','sticker','too_big','on_tap'})
    token(media['id'])
    check(media['kind'] in MEDIA)
    line(media['name'], 255)
    number(media['size'], 0, FILE_MAX)
    if 'mime' in media:
        check(type(media['mime']) is str and re.fullmatch(r'[\w.+-]{1,60}/[\w.+-]{1,120}', media['mime'], re.ASCII))
    for key, most in (('width', 100000), ('height', 100000), ('duration_ms', DAY)):
        if key in media:
            number(media[key], 1 if key != 'duration_ms' else 0, most)
    check(media.get('has_preview', True) is True and media.get('caption', False) is False)
    check('sticker' not in media or media['sticker'] is True and media['kind'] == 'photo')
    check(media.get('too_big', True) is True and media.get('on_tap', True) is True)
    if 'preview' in media:
        image(media['preview'], PREVIEW_MAX)
    if 'ref' in media:
        check(type(media['ref']) is str and 0 < len(media['ref']) <= 1024)


def host(url):
    """The server that an https address leads to. ValueError: not an address that a card may have."""
    check(type(url) is str and len(url) <= ADDRESS_MAX and re.fullmatch(r'https://[!#-;=?-\[\]_a-z~]+', url))
    place = re.split('[/?#]', url[8:], maxsplit=1)[0].lower()
    name, colon, port = place.partition(':')
    check(re.fullmatch('[0-9]{1,5}', port) if colon else True)
    parts = name.split('.')
    check(len(name) <= 253 and len(parts) > 1 and all(re.fullmatch('(?!-)[a-z0-9_-]{1,63}(?<!-)', part) for part in parts))
    check(parts[-1][0].isalpha() and parts[-1] not in ('arpa','home','internal','lan','local','localhost'))
    return place


def scheme(name):
    """What links into the app begin with."""
    check(type(name) is str and re.fullmatch('[a-z][a-z0-9+.-]{1,31}', name))
    check(name not in NEVER and not name.startswith(FAMILIES))


def plain_words(text):
    """What earlier versions wrote in brackets for a message without words."""
    for mark in ('[File] ', '[Link] '):
        if text.startswith(mark):
            return text[len(mark):]
    return {'[Voice]': MEDIA['voice'], '[Sticker]': 'Sticker', **{f'[{word}]': word for word in MEDIA.values()}}.get(text, text)


def validate_card(card):
    shape(card, {'kind','title'}, {'description','site','url','open','id','preview','has_preview','resolve','caption'})
    check(card['kind'] in CARDS)
    line(card['title'], 200)
    if 'description' in card:
        line(card['description'], 500, several=True)
    if 'site' in card:
        line(card['site'], 80)
    if 'url' in card:
        host(card['url'])
    if 'open' in card:
        check(type(card['open']) is str and len(card['open']) <= ADDRESS_MAX)
        check(re.fullmatch(r'[a-z0-9+.-]+:[!#-;=?-\[\]_a-z~]+', card['open']) and '#intent;' not in card['open'].lower())
        scheme(card['open'].partition(':')[0])
    check(('id' in card) == ('preview' in card or 'has_preview' in card))
    if 'id' in card:
        token(card['id'])
    if 'preview' in card:
        image(card['preview'], PREVIEW_MAX)
    check(all(card.get(flag, True) is True for flag in ('has_preview', 'resolve')))
    if card.get('caption', False) is not False:
        line(card['caption'], ADDRESS_MAX)


def validate_rich(event):
    """The fields a text-only source does not send."""
    if 'origin' in event:
        check(type(event['origin']) is str and 0 < len(event['origin']) <= 1024)
    if 'sender_id' in event:
        slug(event['sender_id'])
    if 'media' in event:
        validate_media(event['media'])
    if 'coming' in event:
        validate_coming(event['coming'])
        check('media' not in event and 'card' not in event)
    if 'card' in event:
        validate_card(event['card'])
        # A photo beside a card is the card's picture. Apps that know no cards show it with the text.
        check('media' not in event or event['media']['kind'] == 'photo' and 'sticker' not in event['media'] and 'id' not in event['card'])
    if 'quote' in event:
        shape(event['quote'], (), {'event_id','sender','text'})
        check(event['quote'])
        if 'event_id' in event['quote']:
            slug(event['quote']['event_id'])
        if 'sender' in event['quote']:
            line(event['quote']['sender'], 120)
        if 'text' in event['quote']:
            line(event['quote']['text'], 240, several=True)
    if 'mentions' in event:
        people(event['mentions'], 50)
    if 'expires' in event:
        shape(event['expires'], {'after_s'}, {'at_ms'})
        number(event['expires']['after_s'], 1, STAY)
        number(event['expires'].get('at_ms', 1), 1, now() + STAY * 1000 + 300000)
    check(event.get('forget', True) is True)
    if 'translation' in event:
        shape(event['translation'], {'language', 'text'})
        check(type(event['translation']['language']) is str and LANGUAGE.fullmatch(event['translation']['language']))
        line(event['translation']['text'], TRANSLATED, several=True)
        check(not event.get('recalled'))
    check(not (event.get('edited') or event.get('recalled')) or event.get('update'))
    check(not event.get('removed') or event.get('recalled'))
    check(not event.get('partial') or not event.get('recalled') and 'coming' not in event)


def validate(event, source, *, queued=False, longest=TEXT):
    check(type(event) is dict)
    kind = event.get('kind')
    if 'kind' in event:
        check(type(kind) is str and kind in KINDS)
        required, optional = RECORD | KINDS[kind][0], KINDS[kind][1]
    else:
        required, optional = FIELDS, {*FLAGS,*RICH,'app_name','message_timestamp_ms','rev','reply_id'}
    check(required <= set(event) <= required | optional and event['source'] == source)
    for field in ('source','event_id','thread_id'):
        if field in event:
            slug(event[field])
    check(kind == 'members' or event.get('thread_id') != CONTACTS)
    check(type(event['timestamp_ms']) is int and (queued or now()-7*DAY <= event['timestamp_ms'] <= now()+300000))
    if 'message_timestamp_ms' in event:
        check(type(event['message_timestamp_ms']) is int and 0 < event['message_timestamp_ms'] <= now()+300000)
    check(all(type(event.get(flag,False)) is bool for flag in FLAGS))
    if not kind:
        check(('rev' in event) == event.get('update',False))
    if 'rev' in event:
        check(type(event['rev']) is int and 0 < event['rev'] <= now()+300000)
    if 'reply_id' in event:
        check(event.get('from_me'))
        token(event['reply_id'])
    if 'app_name' in event:
        line(event['app_name'], 80)
    for field in ('thread','sender','text'):
        if field in required and not (kind == 'request' and field == 'text') and kind != 'needs_you':
            line(event[field], longest if field == 'text' else 120, several=field == 'text')
    if not kind:
        validate_rich(event)
    elif kind == 'thread':
        features = event.get('features', [])
        check(type(features) is list and len(set(features)) == len(features) and set(features) <= set(FEATURES))
        if 'picture' in event:
            token(event['picture'])
        if 'member_count' in event:
            number(event['member_count'], 0, 1000000)
        if 'person' in event:
            shape(event['person'], (), {'username','phone','details'})
            check(event['person'] and not event.get('group'))
            contact(event['person'])
            if 'details' in event['person']:
                details(event['person']['details'])
        number(event.get('expires_s', 1), 1, STAY)
        choices = event.get('reaction_choices', 'any')
        if choices != 'any':
            check(type(choices) is list and 0 < len(choices) <= 100 and all(type(c) is str for c in choices) and len(set(choices)) == len(choices))
            for choice in choices:
                line(choice, 32)
    elif kind == 'reactions':
        check(type(event['reactions']) is list and len(event['reactions']) <= 50)
        for reaction in event['reactions']:
            shape(reaction, {'emoji','count'}, {'by','me'})
            line(reaction['emoji'], 32)
            number(reaction['count'], 1, 1000000)
            people(reaction.get('by', []), 100)
            check(reaction.get('me', True) is True)
    elif kind == 'members':
        people(event['members'], 100, optional=(*(CONTACT if event['thread_id'] == CONTACTS else MEMBER),'left'))
    elif kind == 'request':
        line(event['name'], 120)
        check(event['text'] == '' or not line(event['text'], 500, several=True))
        check(event['state'] in ('waiting','accepted','declined','expired') and type(event.get('can_decline', False)) is bool)
        if 'picture' in event:
            token(event['picture'])
    elif kind == 'typing':
        check(event['what'] in ('text','voice','none') and ('name' not in event or not line(event['name'], 120)))
    elif kind == 'link':
        check(event['state'] in ('ok','starting','down'))
        check('checked_ms' not in event or event['state'] == 'ok')
        for time in ('since_ms','checked_ms'):
            number(event.get(time, 1), 1, now()+300000)
    elif kind == 'needs_you':
        check(event.get('done', True) is True and ('done' in event) != ('title' in event and 'text' in event))
        check('done' not in event or not set(event) & KINDS[kind][1] - {'done'})
        for field, most in (('title', 120), ('text', 500), ('text_desktop', 500)):
            if field in event:
                line(event[field], most)
        if 'open' in event:  # an app and nothing in it
            check(type(event['open']) is str and event['open'].endswith('://') and len(event['open']) <= 34 and 'thread_id' not in event)
            scheme(event['open'][:-3])
    elif kind == 'contact_request':
        token(event['event_id'])
        check(event['state'] in ('waiting','accepted','declined','expired'))
        if 'name' in event:
            line(event['name'], 200)
        if 'picture' in event:
            token(event['picture'])
        if 'contact' in event:
            slug(event['contact'])
    elif kind == 'app':
        image(event['icon'], ICON_MAX)
        if 'add_contact' in event:
            adds = event['add_contact']
            shape(adds, {'by'}, {'labels','asks','greeting','own_greeting','remark'})
            by, labels = adds['by'], adds.get('labels', {})
            check(type(by) is list and by and len(set(by)) == len(by) and set(by) <= {'username','phone'} and type(labels) is dict and set(labels) <= set(by))
            for label in labels.values():
                line(label, 40)
            check(all(adds.get(flag, True) is True for flag in ('asks','own_greeting')))
            number(adds.get('greeting', 1), 1, 200)
            number(adds.get('remark', 1), 1, 64)
        if 'scheme' in event:
            scheme(event['scheme'])
        if 'contact_code' in event:
            code = event['contact_code']
            line(code, 500)
            check(len(code.encode()) <= 500 and code == code.strip())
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


def seal_binary(key, fields, data=b''):
    """Fields and bytes in one frame, for what does not fit the small one."""
    head = encode(fields)
    nonce = os.urandom(12)
    return BINARY + nonce + AESGCM(key).encrypt(nonce, len(head).to_bytes(4, 'big') + head + data, BINARY)


def open_binary(key, frame):
    check(32 < len(frame) <= CHUNK + LIMIT and frame[:4] == BINARY)
    plain = AESGCM(key).decrypt(frame[4:16], frame[16:], BINARY)
    size = int.from_bytes(plain[:4], 'big')
    fields = json.loads(plain[4:4+size].decode('utf8'), object_pairs_hook=unique)
    check(type(fields) is dict)
    return fields, plain[4+size:]


def open_plain(path, root=None):
    """A regular file, opened without following a link anywhere in its path, or below `root` when that is given."""
    path = os.fspath(path)
    check(os.path.isabs(path) and '\0' not in path)
    if root is None:
        parts = path.split('/')[1:]
        if sys.platform == 'darwin' and parts[0] in ('tmp', 'var', 'etc'):
            parts.insert(0, 'private')  # links of the system itself
        root = '/'
    else:
        relative = os.path.relpath(os.path.normpath(path), os.path.normpath(os.fspath(root)))
        parts, root = relative.split('/'), os.path.realpath(root)
    parts = [part for part in parts if part not in ('', '.')]
    check(parts and '..' not in parts)
    folder = os.open(root, os.O_RDONLY | os.O_DIRECTORY)
    try:
        for part in parts[:-1]:
            inner = os.open(part, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=folder)
            os.close(folder)
            folder = inner
        file = os.open(parts[-1], os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=folder)
    finally:
        os.close(folder)
    if not stat.S_ISREG(os.fstat(file).st_mode):
        os.close(file)
        check(False)
    return os.fdopen(file, 'rb')


def unseal(key, frame, source, *, queued=False, longest=TEXT):
    return validate(unpack(key,frame),source,queued=queued,longest=longest)


SIGN = re.compile(r'`|\*\*|__|~~|\|\|')
SIGNS = ('```', '`', '**', '__', '~~', '||')     # as the apps look for them


def styled(text, features):
    """Where styles and hidden words lie in a text: [(start, end, begin, end sign)] with the signs, the outer before the inner. The apps' rules, PROTOCOL.md."""
    found, hides = [], 'hide' in features or 'format' not in features      # neither: nobody said, and `||` is covered

    def word(sign):
        return sign.isascii() and sign.isalnum()

    def opens(sign, at, start, to, inside):
        if start >= to or sign == '```' and inside:
            return False
        before = text[at-1:at]
        return sign[0] == '`' or not (text[start].isspace() or sign == '__' and (word(before) or before == '_') or sign == '**' and before.isdigit() and text[start].isdigit())

    def closes(sign, start, to):
        at = text.find(sign, start, to)
        if sign[0] == '`':
            return at if at > start and (text[start:at].strip() if sign == '```' else '\n' not in text[start:at]) else -1
        while at >= 0:
            while at + 2 < to and text[at+2] == sign[0]:
                at += 1
            if at > start and not text[at-1].isspace() and not (sign == '__' and word(text[at+2:at+3])) and text[start:at].strip(sign[0]):
                return at
            at = text.find(sign, at + 2, to)
        return -1

    def walk(at, to, inside):
        endless = set()                         # none after it has an end either
        while at < to:
            begin = SIGN.search(text, at, to)
            if not begin:
                return
            at = begin.start()
            sign = next((s for s in SIGNS if s not in inside and s not in endless and text.startswith(s, at) and opens(s, at, at + len(s), to, inside)), None)
            end = closes(sign, at + len(sign), to) if sign else -1
            if end < 0:
                endless.add(sign)
                at += not sign
                continue
            if hides if sign == '||' else 'format' in features:
                found.append((at, end + len(sign), *(('```\n', '\n```') if sign == '```' else (sign, sign))))
            if sign[0] != '`':
                walk(at + 2, end, inside + (sign,))
            at = end + len(sign)
    walk(0, len(text), ())
    return found


def pieces(text, features=()):
    """A long text as several, cut at a line or a space where there is one, and never inside an emoji. A style or hidden words that go on in the next one
    end in this one and begin again there: else the signs would show, and the words be open."""
    text = text.strip()
    runs = styled(text, features)
    if not runs:
        return _pieces(text)
    found, at, most, begin = [], 0, TEXT - 30, ''      # room for the signs of all styles, twice

    def add(at, end, over):
        words = text[at:end].rstrip()
        piece = begin + words + ''.join(run[3] for run in reversed(over))
        covered, off = [run[:2] for run in styled(piece, ('hide',))], len(begin) - at
        for start, stop, sign, _ in runs:
            start, stop = max(start, at) + off, min(stop, at + len(words)) + off
            if sign == '||' and start < stop and not any(a <= start and stop <= b for a, b in covered):
                piece = '||' + piece.replace('|', '¦').replace('`', '´') + '||'   # odd signs beside it would open it: all of it is covered then
                break
        found.append(piece)

    while len(text) - at > most:
        end = max(text.rfind('\n', at + most // 2, at + most), 0) or max(text.rfind(' ', at + most // 2, at + most), 0) or at + len(_pieces(text[at:at+most+1], most)[0])
        for start, stop, first, last in reversed(runs):     # not in a sign or right beside it
            if start < end < start + len(first.strip()) + 1:
                end = start if start > at else end
            elif stop - len(last.strip()) - 1 <= end < stop:
                end = stop
        over = [run for run in runs if run[0] < end < run[1]]
        add(at, end, over)
        begin = ''.join(run[2] for run in over)
        at = end
        while at < len(text) and (text[at] == '\n' if begin.endswith('\n') else text[at].isspace()):
            at += 1
    if at < len(text):
        add(at, len(text), [])
    return found


def _pieces(text, most=TEXT):
    found = []
    while len(text) > most:
        end = max(text.rfind('\n', most // 2, most), 0) or max(text.rfind(' ', most // 2, most), 0)
        if not end:
            end = most
            while end > most - 40 and (text[end] in '\u200d\ufe0f' or text[end-1] == '\u200d' or unicodedata.combining(text[end])
                                       or '\U0001f3fb' <= text[end] <= '\U0001f3ff' or '\U0001f1e6' <= text[end] <= '\U0001f1ff'):
                end -= 1
        found.append(text[:end].rstrip())
        text = text[end:].lstrip()
    return [*found, text]


def _script(letter):
    return unicodedata.name(letter, '').split(' ')[0].split('-')[0]


def named(text, mentioned, members):
    """Who of `mentioned` ({id: name}) the text really names: "@" and the whole name, and no other member it could be.
    Earlier apps also give the one whose name only begins like the one in the text."""
    names = {i: about['name'] for i, about in members.items() if about.get('name') and not about.get('left')}
    names.update({i: name for i, name in mentioned.items() if i in names})
    times = {}
    for at in (i for i, letter in enumerate(text) if letter == '@'):
        before, rest = text[at-1:at], text[at+1:]
        if before.isalnum() and before.isascii():
            continue  # an address
        here = {i for i, name in names.items() if rest.startswith(name)}
        if not here:
            continue
        name = max((names[i] for i in here), key=len)
        after, then = rest[len(name):len(name)+1], rest[len(name)+1:len(name)+2]
        if after.isalnum() and _script(after) == _script(name[-1]) or unicodedata.combining(after or ' ') or after in ('-', '_', '.', '@') and then.isalnum():
            continue  # a longer word
        times[name] = times.get(name, 0) + 1
    found = set()
    for name, often in times.items():
        whose = {i for i in mentioned if names.get(i) == name}
        if len(whose) <= often:  # more of that name than the text has: nobody knows which
            found |= whose
    return found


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
        self.db.execute('PRAGMA journal_mode=WAL')  # synchronous stays FULL: what was accepted survives a power cut
        self.lock = threading.Lock()
        self.delivery = threading.Lock()
        self.available = threading.Condition(self.lock)
        self.polls, self.sessions = {}, set()
        with self.db:
            self.db.execute("CREATE TABLE IF NOT EXISTS replies(id BLOB PRIMARY KEY, created INTEGER, frame BLOB, state TEXT, lease INTEGER)")
            self.db.execute("CREATE INDEX IF NOT EXISTS replies_state ON replies(state,lease)")
            if 'lane' not in [row[1] for row in self.db.execute('PRAGMA table_info(replies)')]:
                # Answers of one lane go out one after the other. `rich`: more than text.
                self.db.execute('ALTER TABLE replies ADD COLUMN lane BLOB')
                self.db.execute('ALTER TABLE replies ADD COLUMN rich INTEGER NOT NULL DEFAULT 0')
            if 'holder' not in [row[1] for row in self.db.execute('PRAGMA table_info(replies)')]:
                self.db.execute('ALTER TABLE replies ADD COLUMN holder TEXT')  # the connector process that has it
            if 'goes_on' not in [row[1] for row in self.db.execute('PRAGMA table_info(replies)')]:
                self.db.execute('ALTER TABLE replies ADD COLUMN goes_on INTEGER NOT NULL DEFAULT 0')  # from when it holds up no other
            self.db.execute("CREATE INDEX IF NOT EXISTS replies_lane ON replies(lane) WHERE state='pending'")
            self.db.execute('CREATE TABLE IF NOT EXISTS events (id BLOB PRIMARY KEY, created INTEGER, frame BLOB)')
            self.db.execute('CREATE INDEX IF NOT EXISTS events_expiry ON events (created) WHERE frame IS NULL')
            self.db.execute('CREATE INDEX IF NOT EXISTS events_pending ON events(created) WHERE frame IS NOT NULL')
            self.db.execute('CREATE TABLE IF NOT EXISTS records (id BLOB PRIMARY KEY, content BLOB)')
            self.db.execute('CREATE TABLE IF NOT EXISTS config (binding BLOB PRIMARY KEY)')
            binding = self.tag(b'source', source)
            self.db.execute('INSERT INTO config SELECT ? WHERE NOT EXISTS (SELECT 1 FROM config)',(binding,))
            check(self.db.execute('SELECT binding FROM config').fetchall() == [(binding,)])

    def tag(self, purpose, value):
        return hmac.digest(self.key, purpose + b'\0' + value.encode(), 'sha256')

    def event_tag(self, event):
        parts = [event.get(k,'') for k in ('source','thread_id','event_id')]
        if 'kind' in event:
            if event['kind'] != 'thread':
                parts.insert(0, event['kind'])
            return self.tag(b'record', '\0'.join(parts + [str(event['timestamp_ms'])]))
        # Each correction of a message passes once.
        return self.tag(b'event2', '\0'.join(parts + ([str(event['rev'])] if 'rev' in event else [])))

    def push(self, frame):
        event = unseal(self.key, frame, self.source)
        eid = self.event_tag(event)
        if event.get('kind', 'thread') != 'thread':
            return False  # only run.py can pass these on
        with self.lock, self.db:
            self.db.execute('DELETE FROM events WHERE frame IS NULL AND created < ?', (now()-8*DAY,))
            if self.db.execute('SELECT 1 FROM events WHERE id=?',(eid,)).fetchone():
                return False
            if 'kind' in event:
                # A conversation record travels only when it says something new.
                record = self.tag(b'thread', event['source'] + '\0' + event['thread_id'])
                content = self.tag(b'content', encode({**event,'timestamp_ms':0}).decode())
                if self.db.execute('SELECT 1 FROM records WHERE id=? AND content=?',(record,content)).fetchone():
                    return False
            pending = self.db.execute('SELECT count(*) FROM events WHERE frame IS NOT NULL').fetchone()[0]
            total = self.db.execute('SELECT count(*) FROM events').fetchone()[0]
            if pending >= 4096 or total >= 100000:
                raise BufferError()
            self.db.execute('INSERT INTO events VALUES (?,?,?)', (eid, now(), frame))
            if 'kind' in event:
                self.db.execute('INSERT OR REPLACE INTO records VALUES (?,?)', (record, content))
        return True

    def enqueue_reply(self, item, state='pending'):
        check(PLAIN <= set(item) and item["source"] == self.source and type(item["timestamp_ms"]) is int)
        token(item["reply_id"])
        rich = set(item) != PLAIN
        if not (item.get("action") in ("fetch", "needs_you_tap") and item["thread_id"] == ""):  # these may belong to no chat
            slug(item["thread_id"])
        check(rich or SLUG.fullmatch(item["event_id"]) and item["text"])
        check(type(item["text"]) is str and len(item["text"]) <= 3000)
        tag = self.tag(b'reply', item["reply_id"])
        if not now()-REPLY_AGE < item["timestamp_ms"] <= now()+30000:
            state = 'expired'
        # A chat keeps its order. What only reads never waits for what is being sent.
        action = item.get('action', '')
        lane = self.tag(b'lane', '\0'.join([action if action in ('read', 'contact', 'fetch', 'resolve', 'load', 'needs_you_tap') else '', item['thread_id'], item['reply_id']
                                            if action in ('fetch', 'resolve', 'load') else item['event_id'] if action in ('accept', 'decline', 'start', 'add') else '']))
        with self.available, self.db:
            self.db.execute("DELETE FROM replies WHERE state='done' AND created<?",(now()-8*DAY,))
            if self.db.execute("SELECT 1 FROM replies WHERE id=?",(tag,)).fetchone():
                return False
            if action in ('read', 'contact', 'needs_you_tap'):  # the newest says it all
                self.db.execute("UPDATE replies SET state='sent' WHERE lane=? AND state='pending' AND lease=0", (lane,))
            self.db.execute("INSERT INTO replies(id,created,frame,state,lease,lane,rich) VALUES(?,?,?,?,0,?,?)",
                (tag,now(),seal(self.key,item),state,lane,rich))
            self.available.notify_all()
            return True

    def forget(self):
        """A new recipient has seen nothing yet: what the source publishes again passes again."""
        with self.lock, self.db:
            self.db.execute('DELETE FROM events WHERE frame IS NULL')
            self.db.execute('DELETE FROM records')
            self.db.execute("DELETE FROM replies WHERE state='pending'")

    def _reply(self, tag, data):
        obj = unpack(self.key, data)
        check(obj["source"] == self.source and self.tag(b'reply', obj["reply_id"]) == tag)
        return obj

    def poll(self, poll_id, seconds=14, *, rich=False, holding=(), session=None, alive=lambda: True):
        """The next answer. Another one of a chat only comes once the first is finished.
        holding: answers still being worked on, which must not be given out again.
        session: one run of the connector. A new one gets at once what an earlier one left unfinished.
        alive: whether the caller still listens. Nothing is given to one that is gone."""
        end = time.monotonic()+seconds
        with self.available:
            self.polls = {tag:ts for tag,ts in self.polls.items() if ts>time.monotonic()-610}
            check(poll_id not in self.polls and len(self.polls) < 65536)
            self.polls[poll_id] = time.monotonic()
            while alive():
                with self.db:
                    for reply_id in holding:
                        self._hold(reply_id, session)
                    if session and session not in self.sessions:
                        # Lease 1, not 0: it was given out before, so it comes back marked `again`.
                        self.db.execute("UPDATE replies SET lease=1 WHERE state='pending' AND lease>? AND holder IS NOT ?",
                                        (now(), session))
                        self.adding_session(session)
                        self.sessions.add(session)
                    row = self.db.execute("""SELECT id,frame,lease,holder FROM replies r WHERE state='pending' AND lease<=? AND rich<=?
                        AND NOT EXISTS(SELECT 1 FROM replies o WHERE o.lane=r.lane AND o.state='pending' AND o.rowid<r.rowid
                        AND o.rich<=? AND NOT (o.goes_on BETWEEN 1 AND ? AND o.lease>? AND o.holder IS NOT 'later'))
                        ORDER BY rowid LIMIT 1""",(now(),rich,rich,now(),now())).fetchone()
                    if row:
                        tag, data, lease, holder = row
                        item = self._reply(tag,data)
                        if item["timestamp_ms"] <= now()-REPLY_AGE:
                            self.db.execute("UPDATE replies SET state='expired' WHERE id=?",(tag,))
                            continue
                        if self.hand_over(tag, item):
                            continue
                        self.db.execute("UPDATE replies SET lease=?,holder=?,goes_on=? WHERE id=?",
                                        (now()+REPLY_LEASE,session,now()+(FILE_GOES_ON if 'media' in item else GOES_ON),tag))
                        for private in ('path', 'was'):
                            item.pop(private, None)
                        return dict(item, poll_id=poll_id, **({'again': True} if rich and lease and holder != 'later' else {}))
                item = rich and self.moment(session)
                if item:
                    return dict(item, poll_id=poll_id)
                remaining = end-time.monotonic()
                if remaining <= 0:
                    return None
                # An answer whose lease ends meanwhile comes back without anything new arriving.
                self.available.wait(min(remaining, 5))

    def moment(self, session=None):
        """What counts only now and is kept nowhere. Only the hub of run.py has that."""

    def adding_session(self, session):
        pass

    def hand_over(self, tag, item):
        return False

    def answer(self, reply_id, **said):
        check(False)

    def _hold(self, reply_id, session):
        self.db.execute("UPDATE replies SET lease=?,holder=? WHERE id=? AND state IN ('pending','given') AND lease>0 AND holder IS NOT 'later'",
                        (now()+REPLY_LEASE, session, self.tag(b'reply',reply_id)))

    def put_off(self, reply_id):
        """Not done and not begun either: it comes again, not marked `again`."""
        with self.lock, self.db:
            check(self.db.execute("UPDATE replies SET lease=?,holder='later' WHERE id=? AND state='pending' AND lease>0",
                                  (now()+LATER, self.tag(b'reply', reply_id))).rowcount)

    def complete(self, reply_id, status):
        check(status in ('submitted','expired','failed','sent','gone'))
        tag = self.tag(b'reply',reply_id)
        with self.lock, self.db:
            row = self.db.execute("SELECT state,lease FROM replies WHERE id=?", (tag,)).fetchone()
            check(row and (row[0] in ('pending','done',status) or row[0] == 'submitted' and status in ('sent','failed')) and row[1] > 0)
            self.db.execute("UPDATE replies SET state=? WHERE id=? AND state='pending'",(status,tag))
            self.available.notify_all()

    # Only the hub of run.py has these.

    def take_binary(self, path, fields, data):
        """/v1/members, /v1/pictures: ignored here, and files refused."""
        check(path in ('/v1/members', '/v1/pictures'))

    def attachment(self, reply_id, offset):
        check(False)

    def can(self):
        return []

    def results(self):
        with self.lock, self.db:
            self.db.execute("UPDATE replies SET state='expired' WHERE state='pending' AND created<=?", (now()-REPLY_AGE,))
            return [dict(self._reply(tag, data),status=status) for tag,data,status in self.db.execute(
                "SELECT id,frame,state FROM replies WHERE state NOT IN ('pending','given','done','sending') ORDER BY rowid LIMIT 32")]

    def finish(self, reply_id, status=None):
        """This result is delivered. Another one may have come meanwhile."""
        with self.lock, self.db:
            self.db.execute("UPDATE replies SET state='done', frame=NULL WHERE id=? AND state=coalesce(?,state)",
                            (self.tag(b'reply',reply_id), status))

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
            check(self.path in (PATH,"/v1/replies","/v1/results","/v1/members","/v1/pictures","/v1/files","/v1/attachments","/v1/devices")
                  and self.headers.get_content_type() == 'application/octet-stream')
            check('Transfer-Encoding' not in self.headers and len(self.headers.get_all('Content-Length', [])) == 1)
            size = int(self.headers['Content-Length'])
            binary = self.path in ("/v1/members","/v1/pictures","/v1/files")
            check(32 < size <= (CHUNK + LIMIT if binary else LIMIT))
            payload = self.rfile.read(size)
            check(len(payload) == size)
            q = self.server.queue
            if self.path == PATH:
                if q.push(payload):
                    self.server.ready.set()
            else:
                data, content = open_binary(q.key, payload) if binary else (unpack(q.key, payload), b'')
                check(data.pop("source", None) == q.source and type(data.get("timestamp_ms")) is int
                      and abs(data["timestamp_ms"]-now()) < 300000)
                response = self.exchange(q, data, content) or b""
            status = 200 if response else 204
        except BufferError:
            status = 503
        except (ValueError, TypeError, KeyError, InvalidTag, zlib.error, RecursionError):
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

    def listening(self):
        self.connection.settimeout(0)
        try:
            return self.connection.recv(1, socket.MSG_PEEK) != b''
        except BlockingIOError:
            return True
        except OSError:
            return False
        finally:
            self.connection.settimeout(4)

    def exchange(self, q, data, content):
        if self.path == "/v1/replies":
            shape(data, {"poll_id","timestamp_ms"}, {"rich","holding","session"})
            token(data["poll_id"])
            check(data.get("rich", True) is True and type(data.get("holding", [])) is list)
            check(len(data.get("holding", [])) <= 256)
            for reply_id in data.get("holding", []):
                token(reply_id)
            if "session" in data:
                token(data["session"])
            self.server.last_poll = time.monotonic()
            self.server.ready.set()
            more = {"rich": True, "holding": data.get("holding", ()), "session": data.get("session")} if "rich" in data else {}
            item = q.poll(data["poll_id"], alive=self.listening, **more)
            return item and seal(q.key, item)
        if self.path == "/v1/results":
            if "found" in data:  # what a search found
                shape(data, {"reply_id","timestamp_ms","found"})
                check(type(data["found"]) is dict)
                q.answer(data["reply_id"], **data["found"])
                return self.server.ready.set()
            shape(data, {"reply_id","timestamp_ms","status"}, {"message","add"})
            token(data["reply_id"])
            if data["status"] == "later":
                return q.put_off(data["reply_id"])
            q.complete(data["reply_id"], data["status"], **{key: data[key] for key in ("message", "add") if key in data})
            self.server.ready.set()
        elif self.path == "/v1/devices":
            shape(data, {"timestamp_ms"})
            return seal(q.key, {"can": q.can()})
        elif self.path == "/v1/attachments":
            shape(data, {"reply_id","timestamp_ms","offset"})
            token(data["reply_id"])
            number(data["offset"], 0, FILE_MAX)
            fields, piece = q.attachment(data["reply_id"], data["offset"])
            return seal_binary(q.key, fields, piece)
        else:
            answer = q.take_binary(self.path, data, content)
            self.server.ready.set()
            return answer and seal(q.key, answer)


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
            queue.finish(result["reply_id"], result["status"])
        batch = self.exchange({"op":"requests","source":queue.source})
        check(type(batch) is dict and type(batch.get("replies")) is list)
        for item in batch["replies"]:
            if set(item) == PLAIN:  # chats of this bridge offer nothing but text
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
            delay = min(delay*2, 60)
        finally:
            if sender:
                sender.close()


def post(port, key, event):
    conn = http.client.HTTPConnection(HOST, port, timeout=10)
    try:
        conn.request("POST", PATH, seal(key,event), {"Content-Type":"application/octet-stream"})
        status = conn.getresponse().status
        if status == 503:
            raise BlockingIOError("The bridge is busy. Try the same message again.")
        check(status == 204)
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
        def stop(*_):
            raise KeyboardInterrupt
        signal.signal(signal.SIGTERM, stop)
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
