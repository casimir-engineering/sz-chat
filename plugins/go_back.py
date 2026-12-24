#!/usr/bin/env python3
"""Makes one app's folder readable for the bridge from before cards. First stop run.py and the app's connector.

    python3 -B go_back.py --base ~/.sz-example

It takes out what that bridge does not know: cards (their words and pictures stay), usernames, phone numbers, stickers
as such, the app's link scheme, and wishes for a card's address that nobody has answered. A copy of the queue is made
beside it first. Then start the earlier run.py. What the devices already have does not change."""
import argparse
import os
import sqlite3
import sys

import base
import bridge

MEMBER = ('username', 'phone', 'chat')


def plain(event):
    for key in ('card', 'person', 'scheme'):
        event.pop(key, None)
    media = event.get('media')
    if media:
        media.pop('sticker', None)
    for member in event.get('members', []):
        for key in MEMBER:
            member.pop(key, None)
    return event


def main():
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--base', required=True, help='private folder of the app')
    folder = base.Base(parser.parse_args().base)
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
    changed = dropped = 0
    with db:
        for seq, frame in db.execute('SELECT seq,frame FROM log WHERE frame IS NOT NULL').fetchall():
            event = bridge.unseal(key, frame, about['source'], queued=True)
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
            if bridge.unpack(key, frame).get('action') == 'resolve':
                db.execute("UPDATE replies SET state='failed' WHERE id=?", (name,))
                dropped += 1
    db.close()
    print(f'Ready for the earlier bridge: {changed} entries changed, {dropped} wishes dropped. The copy: {copy}')


if __name__ == '__main__':
    main()
