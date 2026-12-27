#!/usr/bin/env python3
"""Makes one app's folder readable for the bridge from before cards. First stop run.py and the app's connector.

    python3 -B go_back.py --base ~/.sz-example

It takes out what that bridge does not know: cards (their words and pictures stay), usernames, phone numbers and what
else a contact says, stickers as such, empty pictures for what is still on its way (the word stays), the app's link
scheme and contact code, choice of reactions, what the app needs the person for (say needs_you_done first and wait a minute, or it stays
on their screens), and wishes for an address, a picture or a chat that nobody has answered. A copy of the queue is made
beside it first. Then start the earlier run.py. What the devices already have does not change.

--one: only to the version right before this one, which knows all of that but no adding of contacts: that the app can do it
is taken out, and what became of requests that the person sent. A request that nobody took yet ends as expired, one under
way as unsure. Nothing else changes."""
import argparse
import os
import sqlite3
import sys

import base
import bridge
import store

MEMBER = ('username', 'phone', 'chat', 'start')


def plain(event):
    for key in ('translation', 'card', 'coming', 'person', 'reaction_choices', 'scheme', 'contact_code', 'add_contact', 'removed', 'for_older', 'partial'):
        event.pop(key, None)
    if 'features' in event:
        event['features'] = [feature for feature in event['features'] if feature not in ('load', 'contact', 'typing', 'format', 'hide')]
    media = event.get('media')
    if media:
        media.pop('sticker', None)
        media.pop('too_big', None)
        media.pop('on_tap', None)
    for member in event.get('members', []):
        for key in MEMBER:
            member.pop(key, None)
    return event


def main():
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--base', required=True, help='private folder of the app')
    parser.add_argument('--one', action='store_true', help='only to the version right before this one')
    args = parser.parse_args()
    folder = base.Base(args.base)
    lock = folder.lock('run')
    if not lock:
        sys.exit('run.py is still running for this app. Stop it first.')
    key, about = bridge.read_key(folder.key), folder.load()
    copy = folder.queue / 'queue-before-going-back.sqlite'
    if copy.exists():
        sys.exit(f'{copy} is there already. Move it away first.')
    db = sqlite3.connect(folder.queue / 'queue.sqlite')
    with sqlite3.connect(copy) as kept:
        db.backup(kept)
    db.close()
    waiting = store.Store(folder.queue, key, about['source'], about)
    waiting.end_adding()
    if not args.one:
        waiting.let_all_go()  # messages that wait for a word on whether they are replies
    waiting.db.close()
    if args.one:
        return print(f'Ready for the version before. The copy: {copy}')
    db = sqlite3.connect(folder.queue / 'queue.sqlite')
    changed = dropped = 0
    with db:
        for seq, frame in db.execute('SELECT seq,frame FROM log WHERE frame IS NOT NULL').fetchall():
            event = bridge.unseal(key, frame, about['source'], queued=True)
            if event.get('kind') == 'needs_you':  # that bridge can never say that it is done
                db.execute('DELETE FROM log WHERE seq=?', (seq,))
                changed += 1
                continue
            before = bridge.encode(event)
            if bridge.encode(plain(event)) != before:
                db.execute('UPDATE log SET frame=? WHERE seq=?', (bridge.seal(key, event), seq))
                changed += 1
        for room, frame in db.execute('SELECT room,frame FROM people').fetchall():
            people, rest = bridge.open_binary(key, frame)
            for member in people.values():
                for name in MEMBER:
                    member.pop(name, None)
            db.execute('UPDATE people SET frame=? WHERE room=?', (bridge.seal_binary(key, people, rest), room))
        for name, frame in db.execute("SELECT id,frame FROM replies WHERE state='pending'").fetchall():
            if bridge.unpack(key, frame).get('action') in ('resolve', 'load', 'contact', 'start', 'needs_you_tap'):
                db.execute("UPDATE replies SET state='failed' WHERE id=?", (name,))
                dropped += 1
    db.close()
    print(f'Ready for the earlier bridge: {changed} entries changed, {dropped} wishes dropped. The copy: {copy}')


if __name__ == '__main__':
    main()
