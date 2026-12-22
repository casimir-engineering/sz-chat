"""Private helper bridge on disposable, loopback-only peers. No UI, ADB or OS alerts."""
import os
import subprocess
import tempfile
import time
from pathlib import Path

os.environ.setdefault("ANDROID_SERIAL", "unused")
from check import BIN, Test, Peer, uid

def exercise(t):
    assert subprocess.check_output([BIN/"szchat-helper", "--version"], text=True).endswith("local-only\n")
    a = Peer(t, "desktop", [BIN/"szchat-helper"], dict(t.env, SZFRIENDS_STATE_DIR=str(t.a)), t.a, notifications=True)
    b, c = [Peer(t, name, [BIN/"qa-peer", path], dict(t.env, SZFRIENDS_STATE_DIR=str(path),
                 SZFRIENDS_TEST_LOOPBACK=str(t.net))) for name, path in [("second",t.b), ("third",t.c)]]
    def notice(kind, thread):
        end = time.monotonic()+10
        while not a.alerts:
            a.next(end)
        event = a.alerts.pop(0)
        assert event["type"] == "szchat."+kind, event
        body = event.get("request", event)
        assert body["thread"] == thread and "open" not in body, body
        return body

    a.sub("list")
    thread = a.ask("open_conversation",conversation_id=t.ab)["subscription"]
    a.ask("set_focus",conversation_id=None)
    fields = dict(conversation_id=t.ba, text="Ping "+uid(),client_token=uid())
    b.ask("send_message",**fields)
    b.ask("send_message",**fields)
    note = notice("notification", t.ab)
    assert note["kind"] == "message" and note["reply"] and fields["text"] in note["body"], note
    a.ask("set_focus",conversation_id=t.ab)
    notice("withdraw", t.ab)
    text = "Focused "+uid()
    b.ask("send_message",conversation_id=t.ba,text=text,client_token=uid())
    a.wait(thread,lambda d:any(m.get("text")==text for m in d["items"]))
    time.sleep(1.2)
    a.ask("set_focus",conversation_id=None)
    assert not a.alerts
    a.ask("set_notifications", preview=False)
    hidden = "Hidden "+uid()
    b.ask("send_message",conversation_id=t.ba,text=hidden,client_token=uid())
    note = notice("notification",t.ab)
    assert hidden not in str(note), note
    a.ask("set_focus",conversation_id=t.ab)
    notice("withdraw", t.ab)
    a.ask("set_focus",conversation_id=None)
    a.ask("set_notifications", preview=True)
    print("Direct incoming, idempotency, focus, withdrawal and disabled preview passed",flush=True)
    lists = [p.sub("groups") for p in (b,c)]
    gid = a.ask("create_group",distribution="owner",title="Test group",
                conversation_ids=[t.ab,t.ac],client_token=uid())["group_id"]
    for p,k in zip([b,c], lists):
        p.wait(k,lambda d:any(x["group_id"]==gid and x["state"]=="invited" for x in d["groups"]))
        p.ask("accept_group",group_id=gid)
    g = a.sub("group_conversation",group_id=gid)
    a.wait(g,lambda d:d.get("joined_count")==3)
    b.wait(b.sub("group_conversation",group_id=gid), lambda d:d.get("can_send"))
    text = "Hi "+uid()
    b.ask("send_group_message",group_id=gid,text=text,client_token=uid())
    key = "group:"+gid
    note = notice("notification",key)
    assert note["title"]=="Test group" and note["kind"]=="group" and note["body"]=="Phone: "+text, note
    a.ask("set_focus",conversation_id=key)
    notice("withdraw",key)
    text = "Focused group "+uid()
    b.ask("send_group_message",group_id=gid,text=text,client_token=uid())
    a.wait(g,lambda d:any(m.get("text")==text for m in d["messages"]))
    a.ask("set_focus",conversation_id=None)
    assert not a.alerts
    print("Three-peer group sender, body, focus and withdrawal passed")

with tempfile.TemporaryDirectory(dir="/tmp", prefix="sznotify.") as tmp:
    test = Test(Path(tmp).resolve())
    try:
        exercise(test)
    finally:
        test.cleanup()
