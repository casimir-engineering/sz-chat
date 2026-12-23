"""End-to-end check only for the dedicated, empty szPlugins34 AVD on port 5648."""
import contextlib
import threading
from pathlib import Path
import re
import secrets
import sqlite3
import subprocess
import sys
import tempfile
import time
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT.parent))
import bridge

SOURCE = 'app.shenzhen.source'
TEST = 'test.szchat.synthetic'
OTHER = 'test.szchat.other'


def require(ok, reason):
    if not ok:
        raise RuntimeError(reason)


def adb(*args, data=None):
    result = subprocess.run(['adb', '-s', 'emulator-5648', *args], input=data, capture_output=True, timeout=25)
    require(not result.returncode, "Test ADB command failed")
    return result.stdout.decode().strip()


def guard():
    require(adb('shell', 'getprop', 'ro.kernel.qemu') == '1'
            and adb('emu', 'avd', 'name').splitlines()[0] == 'szPlugins34', "Wrong AVD")


def tap(label):
    for _ in range(3):
        xml = adb('exec-out', 'uiautomator', 'dump', '/dev/tty')
        if '</hierarchy>' not in xml:
            continue
        for node in ET.fromstring(xml.split('</hierarchy>', 1)[0] + '</hierarchy>').iter('node'):
            if node.get('package') not in (SOURCE, 'android', 'com.android.settings'):
                continue
            if label is None:
                if node.get('password') != 'true':
                    continue
            elif node.get('text', '').lower() != label.lower():
                continue
            x1, y1, x2, y2 = map(int, re.findall(r'\d+', node.get('bounds')))
            adb('shell', 'input', 'tap', str((x1 + x2) // 2), str((y1 + y2) // 2))
            time.sleep(.3)
            return
    raise RuntimeError("Missing fixture screen control " + (label or "key"))


def post(mode='message', package=TEST):
    adb('shell', 'am', 'start', '-W', '-n', package + '/' + TEST + '.Sample', '--es', 'mode', mode)
    time.sleep(.4)


def main(paired_reply=None):
    guard()
    with tempfile.TemporaryDirectory() as tmp, contextlib.ExitStack() as cleanup:
        key = Path(tmp) / 'key'
        state = Path(tmp) / 'queue'
        bridge.new_key(key)
        # Exercise the actual HTTP parser and cryptographic receiver. Inject only
        # two transient queue errors, then a permanent rejection on a later post.
        sent = []
        class TestQueue(bridge.Queue):
            reject = False
            def push(self, frame):
                sent.append((time.monotonic(), frame))
                if self.reject:
                    raise ValueError()
                if len(sent) <= 2:
                    raise BufferError()
                return super().push(frame)

        queue = TestQueue(state, bridge.read_key(key), TEST)
        cleanup.callback(queue.db.close)
        server = cleanup.enter_context(bridge.ThreadingHTTPServer((bridge.HOST, 38473), bridge.Ingress))
        server.queue, server.ready = queue, threading.Event()
        server.stopping = threading.Event()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        cleanup.callback(server.shutdown)
        cleanup.callback(server.stopping.set)
        adb('reverse', '--no-rebind', 'tcp:38473', 'tcp:38473')
        cleanup.callback(adb, 'reverse', '--remove', 'tcp:38473')
        for package, name in [(TEST, 'fixture'), (OTHER, 'unselected'), (SOURCE, 'source')]:
            require(not adb('shell', 'pm', 'list', 'packages', package), "Expected fresh emulator without test packages")
            require('Success' in adb('install', '--no-incremental', str(ROOT / 'out' / (name + '.apk'))), 'Install failed')
            cleanup.callback(adb, 'uninstall', package)
            adb('shell', 'pm', 'grant', package, 'android.permission.POST_NOTIFICATIONS')

        def start():
            tap(None)
            # Disposable synthetic key on stdin only. Never put it in argv or diagnostics.
            adb('shell', '-T', data=b'input text ' + key.read_bytes())
            time.sleep(.25)
            adb('shell', 'input', 'keyevent', 'KEYCODE_BACK')
            tap('Start forwarding')

        def frames(count):
            time.sleep(.5)
            with contextlib.closing(sqlite3.connect(f"file:{state}/queue.sqlite?mode=ro", uri=True)) as db:
                data = [r[0] for r in db.execute('SELECT frame FROM events WHERE frame IS NOT NULL ORDER BY rowid')]
            require(len(data) == count, f'Expected {count} queued frames, got {len(data)}')
            return data

        def event_at(count):
            return bridge.unseal(queue.key, frames(count)[-1], TEST)

        def reply(event, expected, text='For A', thread=None):
            payload = dict(source=TEST, event_id=event['event_id'], thread_id=thread or event['thread_id'],
                           reply_id=secrets.token_hex(16), text=text, timestamp_ms=bridge.now())
            require(queue.enqueue_reply(payload), "Reply not queued")
            require(not queue.enqueue_reply(payload), "Reply duplicate accepted")
            if expected is not None:
                wait_result(payload['reply_id'], expected)

        def wait_result(reply_id, expected):
            for _ in range(100):
                for result in queue.results():
                    if result['reply_id'] == reply_id:
                        require(result['status'] == expected, f"Reply status {result['status']}, expected {expected}")
                        return
                time.sleep(.2)
            raise RuntimeError("No result from Android")

        def verify(sequence):
            post('verify')
            xml = adb('exec-out', 'uiautomator', 'dump', '/dev/tty')
            tree = ET.fromstring(xml.split('</hierarchy>', 1)[0] + '</hierarchy>')
            require(any(node.get('package') == TEST and node.get('text') == 'Replies ' + sequence
                        for node in tree.iter('node')), "RemoteInput fixture mismatch")
            adb('shell', 'input', 'keyevent', 'KEYCODE_BACK')

        adb('shell', 'input', 'keyevent', 'KEYCODE_WAKEUP')
        adb('shell', 'wm', 'dismiss-keyguard')
        adb('shell', 'am', 'start', '-W', '-n', SOURCE + '/.SourceActivity')
        tap('Allow notification access')
        tap('Allow notification access')
        tap('ALLOW')
        adb('shell', 'input', 'keyevent', 'KEYCODE_BACK')
        post()
        frames(0)
        tap('Choose app')
        tap(TEST)
        start()
        post(package=OTHER)
        for mode in ('plain', 'hidden', 'code', 'old', 'secret', 'self', 'local', 'summary', 'ongoing', 'category', 'masked'):
            post(mode)
        frames(0)
        require(not sent, "Rejected fixture sent to receiver")
        post('duplicate')
        require(server.ready.wait(7), "No successful retry")
        payload = frames(1)[0]
        require(len(sent) == 3 and all(frame == payload for _, frame in sent), "Expected identical sealed retries")
        require(sent[1][0] - sent[0][0] >= .29 and sent[2][0] - sent[1][0] >= 1.19, "Backoff too short")
        queue.reject = True
        post()
        time.sleep(1.7)
        frames(1)
        require(len(sent) == 4, "Permanent rejection should not retry")
        queue.reject = False
        print("PASS HTTP 503 twice then 204, same ciphertext, measured backoffs, HTTP 400 without retry", flush=True)
        require(all(s not in payload for s in (b'Casey', b'room', b'test.szchat')), "Plaintext frame")
        event = bridge.unseal(bridge.read_key(key), payload, TEST)
        require(event['sender'] == 'Casey' and event['thread'] == 'Fixture room'
                and event['text'] == 'Hello from the test room', "Unexpected preview")
        print("PASS explicit opt-in, exact package, blocked variants, authenticated preview and dedupe", flush=True)
        post('alpha')
        require(not event_at(2).get('can_reply'), "Replies need an explicit grant")
        tap('Stop forwarding')
        post('clear')
        post('history')
        frames(2)
        tap('Include recent messages in active notifications')
        tap('Allow the bridge to send replies')
        start()
        old, latest = [bridge.unseal(queue.key, f, TEST) for f in frames(4)[-2:]]
        require(old['text'] == 'Historical message' and not old.get('can_reply'), "History scope")
        require(latest['text'] == 'Incoming history' and latest.get('can_reply'), "Missing live imported target")
        reply(old, 'expired')
        reply(latest, 'submitted')
        verify('A')
        print("PASS opt-in active import, filtered history, current notification only and real RemoteInput", flush=True)
        post('alpha')
        a = event_at(5)
        post('beta')
        b = event_at(6)
        require(a['thread'] == b['thread'] and a['sender'] == b['sender'] and a['thread_id'] != b['thread_id']
                and a.get('can_reply') and b.get('can_reply'), "Ambiguous room selection")
        reply(a, 'expired', thread=b['thread_id'])
        reply(b, 'submitted', 'For B')
        reply(a, 'submitted')
        reply(a, 'expired')
        verify('ABA')
        print("PASS same label and sender, distinct shortcuts, exact targets and single use", flush=True)
        post('alpha')
        stale = event_at(7)
        post('replace')
        newer = event_at(8)
        require(newer['thread_id'] == stale['thread_id'], "Thread identity rotated")
        reply(stale, 'expired')
        post('beta')
        dismissed = event_at(9)
        post('dismiss')
        reply(dismissed, 'expired', 'For B')
        post('shared')
        require(not event_at(10).get('can_reply'), "Shared action")
        reply(newer, 'expired')
        post('clear')
        for i, mode in enumerate(('wrongowner', 'readonly', 'unstable', 'ambiguous'), 11):
            post(mode, OTHER if mode == 'wrongowner' else TEST)
            bad = event_at(i)
            require(not bad.get('can_reply'), "Unsafe action " + mode)
            reply(bad, 'expired')
        verify('ABA')
        print("PASS replaced, dismissed, shared, foreign-UID, immutable, unstable and ambiguous actions blocked", flush=True)
        post('alpha')
        blocked = event_at(15)
        sequence = 'ABA'
        if paired_reply is not None:
            post('beta')
            peer_event = event_at(16)
            require(peer_event.get('can_reply'), 'Peer target unavailable')
            peer_id = paired_reply(queue, peer_event, 'For B')
            wait_result(peer_id, 'submitted')
            sequence += 'B'
            verify(sequence)
            print("PASS paired Friends reply accepted by Android synthetic recipient", flush=True)
        before_revoke = len(sent)
        adb('shell', 'cmd', 'notification', 'disallow_listener', SOURCE + '/' + SOURCE + '.Messages')
        time.sleep(.5)
        reply(blocked, None)
        post()
        time.sleep(1)
        require(len(sent) == before_revoke, 'Unexpected frame with listener access revoked')
        verify(sequence)
        print("PASS stop, explicit restart and Android revocation prevent dispatch", flush=True)


if __name__ == '__main__':
    main()
