"""Encrypted HTTP events → isolated Friends pair → app folders → encrypted source replies."""
import argparse
import json
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile
import threading
import time
import uuid

import bridge

HERE = Path(__file__).resolve().parent
SINK = HERE / 'friends-sink/friends_sink.py'
os.environ["ANDROID_SERIAL"] = "unused"
sys.path.insert(0, str(HERE.parent/'desktop/SZChat/tests/device'))
import check


def until(probe, timeout=12):
    end = time.monotonic()+timeout
    while True:
        result = probe()
        if result:
            return result
        if time.monotonic() > end:
            raise AssertionError('Timed out waiting for local Friends delivery')
        time.sleep(.08)


class Pair:
    def __init__(self, root):
        assert sp.check_output([check.BIN/'szchat-helper','--version'],text=True).endswith('local-only\n')
        cmd = [sys.executable,'-B',SINK,'--profile',root]
        sp.run(cmd+['--init-profile'],check=True,stdout=sp.DEVNULL)
        cmd += ['--helper', check.BIN/'szchat-helper','--settle-seconds','0.25']
        self.fixture = f = check.Test(root)
        try:
            named = json.loads(sp.check_output(cmd+['--set-name','UI requests']))
            assert named == {'name':'UI requests'}
            assert json.loads(sp.check_output(cmd+['--show-id']))['friends_id']
            self.rx = check.Peer(f, "receiver", [check.BIN/'qa-peer',f.b],
                                 dict(f.env,SZFRIENDS_STATE_DIR=str(f.b),SZFRIENDS_TEST_LOOPBACK=str(f.net)))
            self.sender = bridge.Sender(cmd + ['--recipient',f.ab,'--pipe','--replies'], diagnostics=True)
        except Exception:
            f.cleanup()
            raise

    def close(self):
        self.sender.close()
        self.fixture.cleanup()

    def link(self, source, count=1):
        def find():
            return next((a for a in self.rx.ask("plugin_apps")["apps"] if a["source"]==source
                         and a["thread_count"] >= count),None)
        app = until(find)
        if not app["linked"]:
            self.rx.ask("plugin_link",app_id=app["app_id"],linked=True)
        return app["app_id"]

    def reply(self, app, event, text):
        keys = dict(app_id=app,thread_id=event["thread_id"])
        history = self.rx.ask("plugin_history",**keys)
        assert history["can_reply"] and history["event_id"] == event["event_id"]
        token = uuid.uuid4().hex
        for _ in range(2):
            assert self.rx.ask("plugin_reply", **keys, text=text, event_id=event["event_id"],
                               client_token=token)["status"] == "queued"
        return token

    def forward(self, queue, event, text):
        # The source fixture also injected deliberately invalid commands.
        # Keep those local to its negative tests.
        for old in queue.results():
            queue.finish(old["reply_id"])
        queue.drain(self.sender)
        app = self.link(event["source"])
        until(lambda: any(t["event_id"]==event["event_id"] for t in self.rx.ask("plugin_threads",app_id=app)["threads"]))
        token = self.reply(app,event,text)
        def sync():
            self.sender.sync_replies(queue)
            with queue.lock:
                return queue.db.execute("SELECT 1 FROM replies WHERE id=?", (queue.tag(b'reply',token),)).fetchone()
        until(sync)
        until(lambda: any(r["reply_id"] == token for r in queue.results()),timeout=20)
        self.outcome(queue,app,event,token,"submitted",forwarded=True)
        return token

    def outcome(self, queue, app, event, token, expected, forwarded=False):
        def status():
            if forwarded:
                for result in queue.results():
                    if result["reply_id"] == token:
                        self.sender.exchange({"op":"result","item":result})
            else:
                self.sender.sync_replies(queue)
            messages = self.rx.ask("plugin_history",app_id=app,thread_id=event["thread_id"])["messages"]
            matches = [m for m in messages if m["outgoing"] and m["event_id"]==token]
            assert len(matches) <= 1
            return matches and matches[0]["status"] == expected
        until(status)


def expect_refusal(rx, kind, reason, **fields):
    try:
        rx.ask(kind, **fields)
    except AssertionError as err:
        assert reason in str(err), (kind, err)
    else:
        raise AssertionError(f"Accepted invalid {kind}")


def run(root, events):
    pair = Pair(root)
    try:
        rx, source = pair.rx, events[0]['source']
        queue = bridge.Queue(root/'pending', os.urandom(32), source)
        with bridge.ThreadingHTTPServer((bridge.HOST,0),bridge.Ingress) as server:
            server.ready = threading.Event()
            server.queue = queue
            worker = threading.Thread(target=server.serve_forever)
            worker.start()
            try:
                for event in events*2:
                    bridge.post(server.server_port,queue.key,event)
                assert queue.drain(pair.sender) == len(events)
                pair.sender(events[0])
                tids = {e["thread_id"] for e in events}
                app = pair.link(source,len(tids))
                def rows():
                    return rx.ask("plugin_threads",app_id=app)["threads"]
                until(lambda:sum(t["unread"] for t in rows())==len(events))
                assert {r["thread_id"] for r in rows()} == tids
                for event in events:
                    thread = event["thread_id"]
                    history = rx.ask("plugin_history",app_id=app,thread_id=thread)
                    assert all(m["text"] in {e["text"] for e in events if e["thread_id"]==thread} for m in history["messages"])
                    assert any(m["text"]==event["text"] for m in history["messages"])
                    hits = rx.ask("plugin_threads",app_id=app,query=event["text"][:100])["threads"]
                    assert thread in {h["thread_id"] for h in hits}
                target = events[-1]
                tid = target["thread_id"]
                rx.ask("plugin_read", app_id=app,thread_id=tid,seq=history["messages"][-1]["seq"])
                assert all(r["unread"]==0 if r["thread_id"]==tid else r["unread"]>0 for r in rows())
                scope = dict(app_id=app,thread_id=tid)
                if target.get("can_reply"):
                    invalid = dict(**scope,event_id="stale",text="Wrong target",client_token=uuid.uuid4().hex)
                    expect_refusal(rx,"plugin_reply","conflict",**invalid)
                    expect_refusal(rx,"plugin_history","conflict",app_id=app,thread_id="nonexistent")
                    expect_refusal(rx,"plugin_history","invalid_field",app_id="group:unknown",thread_id=tid)
                    token = pair.reply(app,target,"Reply to the second conversation")
                    def sync():
                        pair.sender.sync_replies(queue)
                        return queue.db.execute("SELECT 1 FROM replies").fetchone()
                    until(sync)
                    poll = {"source":source,"timestamp_ms":bridge.now(),"poll_id":uuid.uuid4().hex}
                    def post(path,payload,code):
                        c=bridge.http.client.HTTPConnection(bridge.HOST,server.server_port,timeout=3)
                        try:
                            c.request("POST",path,bridge.seal(queue.key,payload),{"Content-Type":"application/octet-stream"})
                            result=c.getresponse()
                            assert result.status==code, result.status
                            return result.read()
                        finally:
                            c.close()
                    item = bridge.unpack(queue.key,post("/v1/replies",poll,200))
                    assert (item["thread_id"],item["event_id"],item["poll_id"],item["reply_id"]) == (tid,target["event_id"],poll["poll_id"],token)
                    assert item["text"] == "Reply to the second conversation"
                    post("/v1/replies",poll,400)
                    post("/v1/results",dict(source=source,reply_id=token,status="submitted",timestamp_ms=bridge.now()),204)
                    pair.outcome(queue,app,target,token,"submitted")
                    assert not rx.ask("plugin_history",**scope)["can_reply"]
                    invalid["event_id"] = target["event_id"]
                    expect_refusal(rx,"plugin_reply","conflict",**invalid)
                    assert rx.ask("plugin_reply",**scope,event_id=target["event_id"],text="Reply to the second conversation",
                                  client_token=token)["status"] == "queued"
                    assert [r["thread_id"] for r in rx.ask("plugin_threads",app_id=app,query="second conversation")["threads"]]==[tid]
                if source == "test.chat":
                    second = dict(target,source="other.chat",text="Only visible in another app")
                    pair.sender(second)
                    other = pair.link(second["source"])
                    assert app != other
                    assert not rx.ask("plugin_threads",app_id=app,query=second["text"])["threads"]
                    assert rx.ask("plugin_history",app_id=other,thread_id=tid)["can_reply"]
                rx.ask("plugin_link",app_id=app,linked=False)
                expect_refusal(rx,"plugin_history","not_allowed",**scope)
                rx.ask("plugin_link",app_id=app,linked=True)
                rx.ask("block",conversation_id=pair.fixture.ba)
                expect_refusal(rx,"plugin_history","conflict",**scope)
                assert not rx.ask("plugin_apps")["apps"]
                print(f"{len(events)} events, {len(tids)} threads, search and unread isolation passed. Reply exchange tested: {bool(target.get('can_reply'))}")
            finally:
                server.shutdown()
                worker.join()
                queue.db.close()
    finally:
        pair.close()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bin',type=Path,required=True)
    parser.add_argument("--android",action="store_true")
    parser.add_argument('--fixture',type=Path)
    args = parser.parse_args()
    check.BIN = args.bin.resolve()
    if args.fixture:
        records = [json.loads(line) for line in args.fixture.read_text().splitlines()]
    else:
        records = [dict(source='test.chat',app_name='Team',sender='Casey',thread='Design',thread_id=thread,
                        can_reply=True,event_id=str(max(0,i-1)),timestamp_ms=bridge.now()+i,text=text) for i,(thread,text) in enumerate([
                            ('A','Cobalt mockup'), ('B','Violet navigation'),('B','Updated accent')])]
    with tempfile.TemporaryDirectory(dir='/tmp',prefix='szp.') as d:
        if args.android:
            sys.path.insert(0,str(HERE/'android-source/tests'))
            import emulator
            pair = Pair(Path(d).resolve())
            try:
                emulator.main(pair.forward)
            finally:
                pair.close()
        else:
            run(Path(d).resolve(),records)
