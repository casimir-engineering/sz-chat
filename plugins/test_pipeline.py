"""Local-only integration: encrypted HTTP event → Friends → folder → local search."""
import argparse
import json
import os
import re
from pathlib import Path
import subprocess as sp
import sys
import tempfile
import threading

import bridge

HERE = Path(__file__).resolve().parent
SINK = HERE / 'friends-sink/friends_sink.py'
os.environ["ANDROID_SERIAL"] = "unused"
sys.path.insert(0, str(HERE.parent/'desktop/SZChat/tests/device'))
import check


def run(root, events):
    assert sp.check_output([check.BIN/'szchat-helper','--version'],text=True).endswith('local-only\n')
    cmd = [sys.executable,'-B',SINK,'--profile',root]
    sp.run(cmd+['--init-profile'],check=True,stdout=sp.DEVNULL)
    cmd += ['--helper', check.BIN/'szchat-helper','--settle-seconds','0.25']
    fixture = check.Test(root)
    try:
        named = json.loads(sp.check_output(cmd+['--set-name','UI requests']))
        assert named == {'name':'UI requests'}
        assert json.loads(sp.check_output(cmd+['--show-id']))['friends_id']
        receiver = check.Peer(fixture, "receiver", [check.BIN/'qa-peer',fixture.b],
                              dict(fixture.env,SZFRIENDS_STATE_DIR=str(fixture.b),SZFRIENDS_TEST_LOOPBACK=str(fixture.net)))
        folder = receiver.ask("chat_folders_apply", agent=False, revision=0,
                              actions=[dict(op="create", name="UI requests", chat_ids=[fixture.ba])])
        assert folder["folders"][0]["chat_ids"] == [fixture.ba]
        sub = receiver.ask('open_conversation',conversation_id=fixture.ba)['subscription']
        key = os.urandom(32)
        queue = bridge.Queue(root/'pending', key, events[0]['source'])
        with bridge.HTTPServer((bridge.HOST,0),bridge.Ingress) as server:
            server.ready = threading.Event()
            server.queue = queue
            worker = threading.Thread(target=server.serve_forever)
            worker.start()
            try:
                for event in events*2:
                    bridge.post(server.server_port,key,event)
            finally:
                server.shutdown()
                worker.join()
        sender = bridge.Sender(cmd + ['--recipient',fixture.ab,'--pipe'], diagnostics=True)
        try:
            assert queue.drain(sender) == len(events)
            sender(events[0])  # replay after a hypothetical crash between send and queue acknowledgement
            items = receiver.wait(sub,lambda v: len([x for x in v['items'] if x.get('text')]) >= len(events))['items']
            messages = [x['text'] for x in items if x.get('text')]
            assert all(any(e['text'] in m for m in messages) for e in events)
            keyword = re.search(r"[a-zA-Z]{3,}", events[0]["sender"]).group()
            assert all(keyword in e['sender'] for e in events)
            hits = receiver.ask('search_messages',query=keyword,conversation_id=fixture.ba,limit=50)['results']
            assert len(hits) == len(events) and all(h['conversation_id'] == fixture.ba for h in hits)
            assert receiver.ask('chat_folders') == folder
            print(f"{len(events)} unique events delivered and found in the plugin chat. Folder membership preserved.")
        finally:
            sender.close()
            queue.db.close()
    finally:
        fixture.cleanup()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bin',type=Path,required=True)
    parser.add_argument('--fixture',type=Path)
    args = parser.parse_args()
    check.BIN = args.bin.resolve()
    if args.fixture:
        records = [json.loads(line) for line in args.fixture.read_text().splitlines()]
    else:
        records = [dict(source='ux-review',sender='UX review',thread='Desktop UI',thread_id='desktop',
                        event_id=str(i),timestamp_ms=bridge.now(),text=text) for i,text in enumerate([
                            'P1 — Group the review controls.', 'P2 — Increase the contrast of status text.'])]
    with tempfile.TemporaryDirectory(dir='/tmp',prefix='szp.') as d:
        run(Path(d).resolve(),records)
