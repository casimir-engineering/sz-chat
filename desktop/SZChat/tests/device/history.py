"""Exercise the real Qt search panel and local Rust helper with disposable profiles."""
import argparse
import json
import time
import os
from pathlib import Path
import subprocess
import tempfile

os.environ.setdefault("ANDROID_SERIAL", "unused")
import check


def seed(test, plugins):
    sender = check.Peer(test, "desktop", [check.BIN / "szchat-helper"],
                        dict(test.env, SZFRIENDS_STATE_DIR=str(test.a)), test.a)
    peers = [check.Peer(test, name, [check.BIN / "qa-peer", path],
                        dict(test.env, SZFRIENDS_STATE_DIR=str(path),
                             SZFRIENDS_TEST_LOOPBACK=str(test.net)))
             for name, path in (("second", test.b), ("third", test.c))]
    if plugins:
        sub = sender.ask("open_conversation", conversation_id=test.ab)["subscription"]
        for room, text in (("A","Cobalt mockup"),("B","Violet navigation")):
            event = dict(kind="event", source="test.chat", app_name="Team", sender="Casey",
                         thread="Design", thread_id=room, event_id="1", can_reply=True,
                         timestamp_ms=int(time.time()*1000))
            wire = f"Design · Casey\n{text}\nSZP2 " + json.dumps(event)
            peers[0].ask("send_message", conversation_id=test.ba, text=wire, client_token=check.uid())
            sender.wait(sub, lambda d: any(m.get("text")==f"Design · Casey\n{text}" for m in d["items"]))
        return "plugins"
    lists = [p.sub("groups") for p in peers]
    gid = sender.ask("create_group", distribution="owner", title="History",
                     conversation_ids=[test.ab, test.ac], client_token=check.uid())["group_id"]
    for peer, key in zip(peers, lists):
        peer.wait(key, lambda d: any(g["group_id"] == gid and g["state"] == "invited"
                                     for g in d["groups"]))
        peer.ask("accept_group", group_id=gid)
    key = sender.sub("group_conversation", group_id=gid)
    sender.wait(key, lambda d: d.get("joined_count") == 3)
    sender.ask("unsubscribe", subscription=key)
    for i in range(325):
        suffix = f"needle {i}" if i < 52 else f"row {i}"
        sender.ask("send_message", conversation_id=test.ab, text="Direct " + suffix,
                   client_token=check.uid())
        sender.ask("send_group_message", group_id=gid, text="Group " + suffix,
                   client_token=check.uid())
    settings = sender.sub("settings")
    sender.wait(settings, lambda data: data["mesh"]["debug"] is False)
    assert sender.ask("set_mesh", debug=True)["debug"] is True
    direct = sender.ask("open_conversation", conversation_id=test.ab)["subscription"]
    group = sender.sub("group_conversation", group_id=gid)
    downstream_group = peers[1].sub("group_conversation", group_id=gid)
    peers[0].ask("send_message", conversation_id=test.ba, text="Direct path", client_token=check.uid())
    peers[0].ask("send_group_message", group_id=gid, text="Group path", client_token=check.uid())
    for view, rows, scope, body, handle in [
        (direct, "items", dict(conversation_id=test.ab), "Direct path", "item_id"),
        (group, "messages", dict(group_id=gid), "Group path", "history_id"),
    ]:
        data = sender.wait(view, lambda d: any(m.get("text")==body for m in d[rows]))
        item = next(m for m in data[rows] if m.get("text")==body)
        result = sender.ask("message_info", message_id=item[handle], **scope)
        print(body, result.get("route"), result.get("hops"), result.get("forwarded", False))
        assert result == {"route": "lan", "hops": 1}
        if view == group:
            assert data["unread_count"] == 1
    downstream = peers[1].wait(downstream_group, lambda d: any(m.get("text") == "Group path" for m in d["messages"]))
    forwarded_item = next(m for m in downstream["messages"] if m.get("text") == "Group path")
    forwarded = peers[1].ask("message_info", group_id=gid, message_id=forwarded_item["history_id"])
    print("Forwarded group path", forwarded.get("route"), forwarded.get("hops"), forwarded.get("forwarded"))
    assert forwarded == {"route": "lan", "forwarded": True}
    return gid


def run():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, default=check.BIN)
    parser.add_argument("--plugins", action="store_true")
    args = parser.parse_args()
    check.BIN = args.bin.resolve()
    assert subprocess.check_output([check.BIN / "szchat-helper", "--version"],
                                   text=True).endswith("local-only\n")
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="szh.") as folder:
        test = check.Test(Path(folder).resolve(), qt=True, qt_binary="QtDeviceChats")
        try:
            gid = seed(test, args.plugins)
        finally:
            test.cleanup()
        subprocess.run([check.BIN / "QtDeviceChats", test.ab, "--history", gid],
                       check=True, timeout=60, env=test.env)


if __name__ == "__main__":
    run()
