"""Exercise the actual bridge worker, source API, history pages and reply receipts."""
import argparse
import os
from pathlib import Path
import tempfile
import threading
import time

import bridge
from source_api import AppSource
from test_pipeline import Pair, check, until


def run(root):
    pair = Pair(root)
    command = pair.sender.command
    pair.sender.close()
    key = os.urandom(32)
    queue = bridge.Queue(root/"events", key, "archive.test")
    with bridge.ThreadingHTTPServer((bridge.HOST, 0), bridge.Ingress) as server:
        server.queue = queue
        server.ready, server.stopping = threading.Event(), threading.Event()
        receiver = threading.Thread(target=server.serve_forever)
        worker = threading.Thread(target=bridge.pump, args=(server, command))
        receiver.start()
        worker.start()
        try:
            remote = AppSource(key, queue.source, "Team", server.server_port)
            old = bridge.now() - 365*bridge.DAY
            start = time.monotonic()
            for index in range(105):
                remote.publish(f"room{index}", "1", thread="Design", sender="Ada",
                               text=f"Initial post {index}", message_timestamp_ms=old+index)
            for index in range(2, 64):
                latest = remote.publish("room3", str(index), thread="Design", sender="Casey",
                                        text=f"Mockup {index}", can_reply=True, message_timestamp_ms=old+105+index)
            rx = pair.rx
            def complete():
                return next((a for a in rx.ask("plugin_apps")["apps"] if a["unread"] == 167), None)
            app = until(complete, timeout=65)
            imported = time.monotonic() - start
            assert app["thread_count"] == 105
            app_id = pair.link(queue.source, count=105)
            def threads(offset=0, query=""):
                return rx.ask("plugin_threads", app_id=app_id, offset=offset, query=query)
            page1, page2 = threads(), threads(100)
            assert len(page1["threads"]) == 100 and page1["more"]
            assert len(page2["threads"]) == 5 and not page2["more"]
            assert len({t["thread_id"] for t in page1["threads"]+page2["threads"]}) == 105
            assert [t["thread_id"] for t in threads(query="Mockup 47")["threads"]] == ["room3"]
            assert len(threads(query="Ada")["threads"]) == 100
            scope = dict(app_id=app_id, thread_id="room3")
            def history(**opts):
                return rx.ask("plugin_history", **scope, **opts)
            recent = history()
            older = history(before=recent["messages"][0]["seq"])
            assert recent["more"] and not older["more"]
            assert len(recent["messages"]) == 50 and len(older["messages"]) == 13
            assert older["messages"][0]["timestamp_ms"] == old+3
            assert history(query="mockup 47")["messages"][0]["text"] == "Mockup 47"
            token = pair.reply(app_id, dict(thread_id="room3", event_id=latest), "Agreed")
            reply = remote.next_reply()
            assert reply and reply.thread_id == "room3" and reply.reply_id == token and reply.text == "Agreed"
            assert reply.event_id == latest
            remote.finish(reply, "sent")
            until(lambda: history()["messages"][-1]["status"] == "sent")
            assert history()["can_reply"]
            print(f"Imported 167 messages in {imported:.2f}s locally, 105 separate rooms, 2 pages of rooms and history, verified API reply and sent receipt.")
        finally:
            server.stopping.set()
            server.ready.set()
            server.shutdown()
            receiver.join()
            worker.join(50)
            assert not worker.is_alive()
            queue.db.close()
            pair.fixture.cleanup()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, required=True)
    check.BIN = parser.parse_args().bin.resolve()
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="sz-archive.") as temp:
        run(Path(temp).resolve())
