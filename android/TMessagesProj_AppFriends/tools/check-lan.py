#!/usr/bin/env python3
"""Run SZ Chat on two or three new, silent API 35 szlan* emulators.
Media counters require a debug build. Other checks use the signed preview.
Use English, 720x1600 at 300 dpi, virtual Wi-Fi and emulator -no-audio. Never clears an app."""
import concurrent.futures
import hashlib
import re
import subprocess
import sys
import time
import uuid
import xml.etree.ElementTree as ET
from pathlib import Path

APP = "app.shenzhen.messenger"
APKS = Path(__file__).resolve().parents[1] / "build/outputs/apk"
APK = APKS / "preview/SZMessenger-preview.apk"
DEBUG_APK = APKS / "debug/SZMessenger-debug.apk"
ACTIVITY = APP + "/org.telegram.friends.MainActivity"


def both(action, *phones):
    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        return list(pool.map(action, phones))


def bounds(node):
    return list(map(int, re.findall(r"\d+", node["bounds"])))


def tap(node):
    l, t, r, b = bounds(node)
    return f"input tap {(l+r)//2} {(t+b)//2}"


def find(nodes, label):
    return next((n for n in nodes if label in (n["text"], n["content-desc"])), None)


class Phone:
    def __init__(self, serial, name):
        assert re.fullmatch(r"emulator-\d+", serial)
        self.serial, self.name = serial, name
        assert self.adb("emu", "avd", "name").splitlines()[0].startswith("szlan")
        assert self.shell("getprop ro.kernel.qemu") == "1"
        assert not self.shell("pm list packages " + APP), "Use a fresh disposable AVD"
        self.ip = None

    def wifi_ips(self):
        # A stale secondary lease can shadow another AVD's primary address.
        return re.findall(r"\binet ([0-9.]+)/", self.shell("ip -4 addr show wlan0"))

    def renew_wifi(self):
        print("Renewing virtual Wi-Fi on", self.serial, flush=True)
        self.shell("svc wifi disable; sleep 2; svc wifi enable")
        for i in range(30):
            if len(self.wifi_ips()) == 1:
                return
            if i == 6 and re.search(r"\bAndroidWifi\s+open\b", self.shell("cmd wifi list-networks")):
                self.shell("cmd wifi connect-network AndroidWifi open")
            time.sleep(1)

    def adb(self, *args):
        return subprocess.check_output(["adb", "-s", self.serial, *args], timeout=30, text=True).strip()

    def shell(self, cmd):
        return self.adb("shell", cmd)

    def screen(self):
        xml = self.adb("exec-out", "uiautomator", "dump", "/dev/tty")
        if not xml.startswith("<?"):
            return []
        nodes = [n.attrib for n in ET.fromstring(xml.split("</hierarchy>")[0] + "</hierarchy>").iter("node")]

        assert not any(n["class"] == "android.webkit.WebView" and n["package"] == APP for n in nodes)
        return nodes

    def wait(self, label, timeout=14):
        until = time.monotonic() + timeout
        while True:
            nodes = self.screen()
            if find(nodes, label):
                return nodes
            if time.monotonic() > until:
                shown = [(n["text"] or n["content-desc"])[:40] for n in nodes if n["text"] or n["content-desc"]]
                raise AssertionError((self.name, "missing", label, shown[:14]))
            time.sleep(.2)

    def press(self, label, timeout=14):
        self.shell(tap(find(self.wait(label, timeout), label)))

    def start(self):
        self.shell("am start -W -n " + ACTIVITY)

    def setup(self, apk=APK):
        assert "Success" in self.adb("install", "--no-incremental", str(apk))
        for p in ["POST_NOTIFICATIONS", "BLUETOOTH_SCAN", "BLUETOOTH_CONNECT", "BLUETOOTH_ADVERTISE"]:
            self.shell(f"pm grant {APP} android.permission.{p}")
        self.shell("settings put secure show_ime_with_hard_keyboard 1; settings put system screen_off_timeout 1800000")
        self.start()
        self.press("Settings")
        self.press("Edit profile")
        self.press("Display name", 25)
        nodes = self.wait("Save")
        field = next(n for n in nodes if n["class"].endswith("EditText"))
        self.shell(f"{tap(field)}; sleep .35; input text {self.name}; input keyevent ENTER")
        self.wait(self.name)
        if "mInputShown=true" in self.shell("dumpsys input_method"):
            self.shell("input keyevent BACK")
        self.press("Back")
        self.wait("My QR code")
        self.press("My QR code")
        self.wait("Copy username")
        self.press("Close")
        for label, control in [("Devices", "Rename"), ("Notifications and sounds", "Background calls"),
                               ("Data and storage", "Delete history"), ("Appearance", "Sunset"),
                               ("App updates", "SZ Chat")]:
            self.press(label)
            self.wait(control)
            self.press("Back")
        self.press("Back")
        home = self.wait("New message")
        assert not find(home, self.name) and not find(home, "Friends"), "Unexpected profile menu in Chats"
        assert sum(n["content-desc"] == "Add friends" for n in home) == 1
        self.press("Add friends")
        add = self.wait("Scan ID or QR code")
        assert find(add, "Send request") and not find(add, "Add by ID")
        self.press("Back")
        self.wait("New message")
        self.press("Nearby")
        self.press("Show for 5 min")

    def audio(self):
        pid = self.shell("pidof " + APP)
        state = self.shell("dumpsys media.audio_flinger")
        # Android 15 AudioFlinger reports the per-track server frame counter in hex.
        record = re.search(r"(?m)^\s*yes\s+\d+\s+" + pid + r"\s+.*?48000\s+\d+\s+([0-9A-Fa-f]{8})\b", state)
        play = re.search(r"(?m)^\s*\d+\s+yes\s+" + pid + r"\s+.*?48000\s+.*?\b([0-9A-Fa-f]{8})\b", state)
        assert record and play, f"{self.name} missing active capture/playback"
        return int(record[1], 16), int(play[1], 16)


def inbox(d):
    # A permission or accessibility overlay can consume a tap. Retry only
    # an idempotent tab selection, never an invitation or a message.
    d.press("Chats")
    state = d.screen()
    if find(state, "Direct voice call") and find(state, "Back"):
        d.shell(tap(find(state, "Back")))
        state = d.screen()
    if find(state, "Profile visibility") and find(state, "Chats"):
        d.shell(tap(find(state, "Chats")))
    d.wait("New message")


def prepare_wifi(phones):
    # All Phone instances have already passed the serial, AVD, qemu and
    # fresh-install checks. Never reset Wi-Fi on an unselected AVD.
    def leases():
        return {d: d.wifi_ips() for d in phones}

    def conflicts(snapshot):
        ips = [ip for addresses in snapshot.values() for ip in addresses]
        return [d for d, addresses in snapshot.items()
                if len(addresses) != 1 or ips.count(addresses[0]) > 1]

    for _ in range(10):
        snapshot = leases()
        if not conflicts(snapshot):
            break
        time.sleep(1)
    # Renew sequentially. A cold boot of several AVDs can race DHCP.
    for d in conflicts(snapshot):
        d.renew_wifi()
    # A unique DHCP address can still have stale routes after an AVD
    # reboot. Refresh both endpoints once, then repeat the entire matrix.
    for attempt in range(2):
        snapshot = leases()
        assert not conflicts(snapshot), ("Missing or overlapping virtual Wi-Fi addresses",
                                         {d.serial: ips for d, ips in snapshot.items()})
        for d in phones:
            d.ip = snapshot[d][0]
        try:
            for src in phones:
                for dst in phones:
                    if src is dst:
                        continue
                    for probe in range(4):
                        try:
                            src.shell("ping -c 1 -W 2 " + dst.ip)
                            break
                        except subprocess.CalledProcessError:
                            if probe == 3:
                                raise
                            time.sleep(.5)
        except subprocess.CalledProcessError:
            if attempt:
                raise
            for endpoint in (src, dst):
                endpoint.renew_wifi()
            continue
        assert snapshot == leases(), "Virtual Wi-Fi changed during the connectivity check"
        break
    print("PASS virtual Wi-Fi", {d.serial: d.ip for d in phones}, flush=True)


def pair(a, b, third=None, apk=APK):
    prepare_wifi([a, b, third] if third else [a, b])
    both(lambda phone: phone.setup(apk), a, b)
    a.press("Invite " + b.name, 35)
    b.press("Accept " + a.name, 25)
    both(lambda d: d.press("Stop"), a, b)

    def open_chat(d):
        # Navigate from the stable inbox. Nearby discoveries can change
        # order between an accessibility dump and a coordinate tap.
        name = (b if d is a else a).name
        nodes = d.screen()
        if find(nodes, "Direct voice call") and find(nodes, name):
            return
        try:
            inbox(d)
        except AssertionError:
            nodes = d.screen()
            if find(nodes, "Direct voice call") and find(nodes, name):
                return
            raise
        d.press(name)
        d.wait("Direct voice call")

    both(open_chat, a, b)
    print("PASS Nearby acceptance and both chats", flush=True)


def contact_details(phone, peer):
    chat = phone.wait("Direct voice call")
    assert not any(node["class"].endswith("ImageButton") and
                   node["content-desc"] == "Conversation details and actions" for node in chat), \
        "Conversation still has a separate contacts button"
    phone.press(peer.name)
    details = phone.wait("Contact info")
    assert find(details, peer.name) and find(details, "Message")
    phone.wait("Copy", 20)
    phone.press("Back")
    chat = phone.wait("Direct voice call")
    assert find(chat, peer.name) and not find(chat, "New message"), "Back did not return to the same chat"
    print("PASS native contact info from chat header and Back to the same chat", flush=True)


def call(a, b, first=True):
    a.press("Direct voice call")
    a.press("Call")
    if first:
        a.press("While using the app")
    start = time.monotonic()
    b.press("Answer", 16)
    print("Incoming call visible within %.1fs including UI polling" % (time.monotonic() - start), flush=True)
    if first:
        b.press("While using the app")
    for nodes in both(lambda d: d.wait("Mute"), a, b):
        assert find(nodes, "Direct · Local network"), "Not direct Wi-Fi"
    for src, dst in [(a, b), (b, a)]:
        sockets = src.shell("ss -tun 2>/dev/null")
        assert re.search(r"udp +ESTAB.*" + re.escape(dst.ip) + r":\d+", sockets), "Missing direct UDP socket"
    before = both(Phone.audio, a, b)
    time.sleep(2)
    after = both(Phone.audio, a, b)
    delta = [[y - x for x, y in zip(old, new)] for old, new in zip(before, after)]
    assert min(map(min, delta)) > 24000, delta
    a.press("Mute")
    a.press("Unmute")
    a.press("End call")
    both(lambda d: d.wait("Direct voice call"), a, b)
    print("PASS", a.name, "to", b.name, "LAN capture/playback frames", delta, "mute, hangup", flush=True)


def chat(a, b):
    # Fill more than a viewport and type a draft before waiting for acknowledgements.
    def field(nodes):
        return next(n for n in nodes if n["class"].endswith("EditText"))

    prefix = "LAN" + uuid.uuid4().hex[:6]
    a.shell(tap(field(a.wait("Direct voice call"))) + "; sleep .6; input text " + prefix + "00")
    send = tap(find(a.wait("Send"), "Send"))
    messages = [prefix + f"{i:02}" for i in range(16)]
    a.shell("; ".join([send] + [f"input text {m}; {send}" for m in messages[1:]] + ["input text NextDraft"]))
    sent, received = both(lambda d: d.wait(messages[-1]), a, b)
    for nodes in (sent, received):
        assert find(nodes, "Newest messages") is None, "List stopped following messages"
        assert bounds(find(nodes, messages[-1]))[3] <= bounds(field(nodes))[1]
        visible = [n["text"] for n in nodes if n["text"].startswith(prefix)]
        assert len(visible) >= 3 and visible == list(reversed(messages[-len(visible):])), visible
    assert field(sent)["text"] == "NextDraft" and field(sent)["focused"] == "true"
    assert "mInputShown=true" in a.shell("dumpsys input_method")
    # The receiver has its keyboard closed. All sixteen rows fit the prescribed AVD.
    assert [n["text"] for n in received if n["text"] in messages] == messages[::-1]
    acknowledged = a.wait("Delivered", 12)
    assert find(acknowledged, messages[-1]) and not find(acknowledged, "Sending…")
    assert field(acknowledged)["text"] == "NextDraft" and field(acknowledged)["focused"] == "true"
    assert "mInputShown=true" in a.shell("dumpsys input_method")
    print("PASS delivery, newest visible on both, focus, IME, order and retained draft", flush=True)
    a.shell("input keyevent BACK")
    # Resume the receiver before placing the next call.
    a.shell("input keyevent HOME")
    time.sleep(.8)
    a.start()
    a.wait("Direct voice call")


def make_group(a, b, c):
    a.shell(tap(next(n for n in a.wait("Direct voice call") if n["class"].endswith("EditText"))))
    time.sleep(.6)
    assert "mInputShown=true" in a.shell("dumpsys input_method")
    both(lambda d: d.press("Back"), a, b)
    for phone in (a, b):
        if find(phone.screen(), "New message") is None:
            inbox(phone)
    a.wait("New message")
    assert "mInputShown=false" in a.shell("dumpsys input_method"), "Keyboard left open in inbox"
    a.press("Nearby")
    a.press("Invite " + c.name, 25)
    c.press("Accept " + a.name, 25)
    c.press("Stop")
    both(inbox, a, c)
    create_group(a, b, c)
    b.press("Message")
    b.shell("input text HelloRoom")
    b.press("Send to group")
    both(lambda d: d.wait("HelloRoom"), a, c)
    assert "mInputShown=true" in b.shell("dumpsys input_method")
    b.shell("input keyevent BACK")
    print("PASS guest message delivered to both peers with keyboard open", flush=True)


def create_group(a, b, c):
    a.press("New message")
    a.press("New group")
    a.press("Group name")
    a.shell("input text LANRoom;sleep .4; input keyevent BACK")
    a.press(b.name)
    a.press(c.name)
    a.press("Review group")
    a.press("Send invitations")

    def join(d):
        d.press("LANRoom", 25)
        d.press("Join group")
        d.wait("Send to group")

    both(join, b, c)
    print("Created and joined LANRoom", flush=True)


def group_call(a, b, c):
    a.press("Call group")
    a.press("Call")
    both(lambda d: d.press("Answer", 20), b, c)
    c.press("While using the app")
    for d in (a, b, c):
        d.wait("Mute")
        print(d.name, d.audio(), flush=True)
    print("Three-way media started", flush=True)


def recent_video(d):
    log = d.adb("logcat", "-d", "-v", "brief", "-s", "SZChat.Calls:I")
    return re.findall(r"video source=(camera|screen) rendered=(\d+) recentTiles=(\d+)", log)


def rendered(d, kind, count, timeout=28):
    # Read *new* onSurfaceTextureUpdated reports. A label, a decoded buffer,
    # or a previous rendering session is insufficient to prove playback.
    mark = len(recent_video(d))
    deadline = time.monotonic() + timeout
    while True:
        samples = recent_video(d)[mark:]
        for k, n, c in samples:
            if k == kind and int(n) >= 30 and int(c) == count:
                print("PASS", d.name, "remote texture", kind, n, "frames, recent tiles", count, flush=True)
                return
        assert time.monotonic() < deadline, ("No fresh remote frames", d.name, kind, count, samples[-5:])
        time.sleep(.4)


def camera(d):
    d.press("Start video")
    d.press("While using the app")
    d.wait("Stop video", 20)
    assert APP in d.shell("dumpsys media.camera").split("Camera service events")[0]


def start_screen(b):
    b.press("Share screen")
    b.press("Choose what to share")
    b.press("A single app")
    b.press("Entire screen")
    b.press("Start")
    b.wait("Stop sharing")


def check_text_priority(d):
    for i, expected in enumerate(("true", "false", "true")):
        nodes = d.wait("Text priority")
        # Compose exposes the text label and its togglable row as
        # separate nodes. Match the checkable row enclosing that label.
        x, y, r, b = bounds(find(nodes, "Text priority"))
        switches = [n for n in nodes if n["checkable"] == "true" and n["package"] == APP
                    and bounds(n)[0] <= x and bounds(n)[1] <= y and bounds(n)[2] >= r and bounds(n)[3] >= b]
        assert len(switches) == 1, switches
        switch = switches[0]
        assert switch["checked"] == expected, switch
        assert find(nodes, "Stop sharing") and APP in d.shell("dumpsys media_projection")
        if i == 2:
            break
        d.shell(tap(switch))
    print("PASS Text priority on, off and on during one projection", flush=True)


def clean_view(d):
    # A blank screen would also hide the buttons. Require fresh frames
    # after hiding and verify Back restores controls without leaving.
    while_hidden = ("Mute", "Hide video", "Leave call", "End call", "Start video")
    for restore in ("input tap 360 480", "input keyevent BACK"):
        d.wait("Hide video")
        d.shell("input tap 360 480")
        rendered(d, "screen", 0)
        hidden = d.screen()
        assert any(n["package"] == APP for n in hidden)
        assert not any(find(hidden, label) for label in while_hidden)
        d.shell(restore)
        visible = d.wait("Hide video")
        assert find(visible, "Mute") and find(visible, "Leave call")
    print("PASS controls hidden during playback, restored by tap and Back", flush=True)


def automatic_screen(a, b, c):
    # Neither viewer has ever requested group video. The first presentation
    # must open on the host and another guest, with no receiver interaction.
    for d in (a, b, c):
        d.wait("3 participants")
    start_screen(b)
    try:
        check_text_priority(b)
        b.shell("input keyevent HOME")
        assert APP in b.shell("dumpsys media_projection")
        both(lambda d: d.wait("Hide video", 20), a, c)
        both(lambda d: rendered(d, "screen", 0), a, c)
        clean_view(a)
        c.press("Hide video")
        time.sleep(3)
        assert not find(c.wait("3 participants"), "Hide video"), "Hide was overridden"
    finally:
        b.start()
        b.press("Stop sharing")
    assert not find(a.wait("3 participants"), "Hide video"), "Presentation stayed open"
    print("PASS automatic screen on both viewers, explicit Hide and stop", flush=True)


def gallery(a, b, c):
    for d in (a, b, c):
        d.wait("3 participants")
    both(camera, b, c)
    a.press("View group video", 20)
    rendered(a, "camera", 2)
    tiles = a.wait("Grid")

    def publisher(d):
        # The room may append a numeric suffix to a publisher name.
        pin = next(n["content-desc"] for n in tiles if n["content-desc"].startswith("Pin " + d.name + " · ")
                   and n["content-desc"].endswith(" · Camera"))
        return pin[len("Pin "):-len(" · Camera")]

    first, second = publisher(b), publisher(c)
    a.shell(tap(find(tiles, f"Pin {first} · Camera")))
    focused = a.wait("Back to grid")
    assert find(focused, first) and not find(focused, second)
    rendered(a, "camera", 1)
    a.press("Grid")
    rendered(a, "camera", 2)
    a.press("Auto")
    print("PASS two simultaneous guest cameras, pin, grid and return to automatic", flush=True)

    # Android 15 MediaProjection on an empty QA emulator. The app's own
    # windows are secure. Switch to the stock launcher to supply pixels.
    b.press("Stop video")
    start_screen(b)
    try:
        b.shell("input keyevent HOME")
        assert APP in b.shell("dumpsys media_projection")
        rendered(a, "screen", 1)
        focused = a.wait("Back to grid")
        assert find(focused, first) and not find(focused, second)
        a.press("Grid")
        rendered(a, "screen", 2)
        rendered(a, "camera", 2)
        mixed = a.wait(f"Pin {first} · Screen")
        assert find(mixed, f"Pin {second} · Camera")
        a.press("Auto")
        rendered(a, "screen", 1)
    finally:
        b.start()
        b.press("Stop sharing")
    a.wait(f"Pin {second} · Camera")
    rendered(a, "camera", 1)
    a.press("Hide video")
    print("PASS automatic screen focus, mixed grid and camera after sharing stopped", flush=True)


def handoff(a, b, c):
    for d in (a, b, c):
        nodes = d.wait("3 participants")
        assert find(nodes, "Mute")
        if d is a:
            assert not find(nodes, "Some people may disconnect if you leave.")
    # These two devices have no direct friendship. A successful standby
    # connection must link the two guests, independently of the creator.
    for src, dst in [(b, c), (c, b)]:
        sockets = src.shell("ss -tun 2>/dev/null")
        assert re.search(r"tcp +ESTAB.*" + re.escape(dst.ip) + r":\d+", sockets), "Missing standby socket"
    print("Confirmed 3 participants and a direct standby connection", flush=True)
    a.press("Leave call")
    a.wait("Call group")
    both(lambda d: d.wait("2 participants", 18), b, c)
    before = both(Phone.audio, b, c)
    time.sleep(2)
    after = both(Phone.audio, b, c)
    delta = [[y - x for x, y in zip(old, new)] for old, new in zip(before, after)]
    print("Post-handoff capture/playback", delta)
    assert min(map(min, delta)) > 24000, delta
    b.press("Leave call")
    for nodes in both(lambda d: d.wait("Send to group"), b, c):
        assert not find(nodes, "Couldn’t reconnect to the group call.")
    print("PASS three-way call and audio after host leaves", flush=True)


if __name__ == "__main__":
    video_test = {"--gallery": gallery, "--auto-screen": automatic_screen}.get(sys.argv[1] if len(sys.argv) > 1 else "")
    media_counters = bool(video_test) or sys.argv[1:2] == ["--video-metrics"]
    apk = DEBUG_APK if media_counters else APK
    if media_counters:
        del sys.argv[1]
    if len(sys.argv) not in ((4,) if video_test else (3, 4)) or len(set(sys.argv)) != len(sys.argv) or not __debug__:
        sys.exit("Use python3 tools/check-lan.py with two or three distinct disposable emulator serials")
    print(apk.name, hashlib.sha256(apk.read_bytes()).hexdigest(), flush=True)
    suffix = uuid.uuid4().hex[:4]
    left, right = Phone(sys.argv[1], "Alpha" + suffix), Phone(sys.argv[2], "Bravo" + suffix)
    third = Phone(sys.argv[3], "Cedar" + suffix) if len(sys.argv) == 4 else None
    pair(left, right, third, apk)
    contact_details(left, right)
    # Advertise the third account only after the other two have left Nearby.
    with concurrent.futures.ThreadPoolExecutor(1) as pool:
        setup = pool.submit(third.setup, apk) if third else None
        call(left, right)
        chat(left, right)
        call(right, left, first=False)
        if setup:
            setup.result()
    if third:
        make_group(left, right, third)
        group_call(left, right, third)
        if video_test:
            video_test(left, right, third)
        handoff(left, right, third)
