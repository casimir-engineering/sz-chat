"""End-to-end check only for the dedicated, empty szPlugins34 AVD on port 5648."""
import contextlib
from http.server import HTTPServer
import threading
from pathlib import Path
import re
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


def main():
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
        server = cleanup.enter_context(HTTPServer((bridge.HOST, 38473), bridge.Ingress))
        server.queue, server.ready = queue, threading.Event()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        cleanup.callback(server.shutdown)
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
                data = [r[0] for r in db.execute('SELECT frame FROM events WHERE frame IS NOT NULL')]
            require(len(data) == count, f'Expected {count} queued frames, got {len(data)}')
            return data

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
        tap('Stop forwarding')
        post()
        frames(1)
        start()
        post()
        frames(2)
        adb('shell', 'cmd', 'notification', 'disallow_listener', SOURCE + '/' + SOURCE + '.Messages')
        time.sleep(.5)
        post()
        frames(2)
        print("PASS stop, explicit restart and Android revocation", flush=True)


if __name__ == '__main__':
    main()
