#!/usr/bin/env python3
"""Exercise SZ Chat notifications over disposable emulator Wi-Fi.

Use fresh API 35 szlan* AVDs with host audio disabled. The second AVD needs a
disposable PIN, instant power-button lock, and private lock-screen content hidden.
The test uses real peer messages and calls. It never reads or enters the PIN.
"""
import argparse
import hashlib
import re
import runpy
import time
import uuid
from pathlib import Path

LAN = runpy.run_path(str(Path(__file__).with_name("check-lan.py")))
RING = runpy.run_path(str(Path(__file__).with_name("check-ringing.py")))
APP, APK = LAN["APP"], LAN["APK"]
Phone, both, bounds, find, tap = (LAN[k] for k in ("Phone", "both", "bounds", "find", "tap"))
expect, focus = RING["expect"], RING["focus"]
CHANNEL = "szchat.messages"
GROUP = "szchat.dialogs"


def active_records(phone, channel):
    report = phone.shell("dumpsys notification --noredact")
    active = report.split("Notification List:", 1)[-1].split("  Snoozed notifications:", 1)[0]
    records = re.split(r"(?m)^    (?=NotificationRecord\()", active)[1:]
    return [
        record for record in records
        if f"pkg={APP} " in record.splitlines()[0] and f"channel={channel} " in record.splitlines()[0]
    ]


def messages(phone):
    return active_records(phone, CHANNEL)


def unique(text):
    return text + uuid.uuid4().hex[:5]


def send(phone, message, group=False):
    button = "Send to group" if group else "Send"
    nodes = phone.wait("Message" if group else "Direct voice call")
    composer = next(n for n in nodes if n["class"].endswith("EditText"))
    phone.shell(f"{tap(composer)}; sleep .4; input text {message}")
    phone.press(button)


def open_private(phone, peer):
    for _ in range(3):
        nodes = phone.screen()
        if find(nodes, "Direct voice call") and find(nodes, peer.name):
            return
        if find(nodes, "New message"):
            phone.press(peer.name)
            phone.wait("Direct voice call")
            return
        if find(nodes, "Chats"):
            LAN["inbox"](phone)
        elif find(nodes, "Back"):
            phone.shell("input keyevent BACK")
    raise AssertionError(f"Could not return to {peer.name}'s direct chat")


def home(phone):
    phone.shell("input keyevent HOME")
    expect(lambda: APP not in focus(phone), "Home did not take focus")


def shade(phone):
    phone.shell("cmd statusbar expand-notifications")


def collapse(phone):
    phone.shell("cmd statusbar collapse")


def message_record(phone, *texts):
    return next((record for record in messages(phone) if all(text in record for text in texts)), None)


def message_action(phone, label):
    shade(phone)
    if not find(phone.screen(), label):
        # Android can collapse the action row even for a single conversation.
        expand = next((node for node in phone.screen() if node["resource-id"].endswith("/expand_button")
                       and node["package"] == "com.android.systemui"), None)
        if expand:
            phone.shell(tap(expand))
    phone.press(label)


def reply(phone, message):
    message_action(phone, "Reply")
    deadline = time.monotonic() + 12
    while time.monotonic() < deadline:
        nodes = phone.screen()
        if any(node["class"].endswith("EditText") for node in nodes):
            phone.shell(f"input text {message}")
            break
    else:
        raise AssertionError("Inline Reply never opened a text field")

    def send_button():
        return next((node for node in phone.screen()
                     if node["enabled"] == "true" and
                     (node["resource-id"].endswith("/remote_input_send")
                      or node["content-desc"] == "Send")), None)

    expect(lambda: send_button() is not None, "Inline Reply never exposed Send")
    phone.shell(tap(send_button()))
    collapse(phone)


def inbox_preview(phone, preview):
    screen = []
    def visible():
        nonlocal screen
        screen = phone.screen()
        return any(preview in node["text"] for node in screen)
    expect(visible, f"Inbox did not show {preview}")
    return screen


def thread_unread(nodes, name):
    title = find(nodes, name)
    assert title, f"Missing {name} in the inbox"

    def encloses(outer, inner):
        l, t, r, b = bounds(outer)
        il, it, ir, ib = bounds(inner)
        return l <= il and t <= it and ir <= r and ib <= b

    def area(node):
        l, t, r, b = bounds(node)
        return (r - l) * (b - t)

    row = min((node for node in nodes if node["clickable"] == "true" and encloses(node, title)),
              key=area)
    return any(node["content-desc"] == "Unread" and encloses(row, node) for node in nodes)


def hide_connection_status(phone):
    # Exercise the actual system channel, not just the app's preference.
    phone.press("Notifications and sounds")
    phone.wait("Background calls")
    if not find(phone.screen(), "Connection status"):
        phone.shell("input swipe 370 1270 370 490 320")
    phone.press("Connection status")
    nodes = phone.wait("Connection status")
    assert "com.android.settings" in focus(phone), "Wrong settings destination"
    switch = next(n for n in nodes if n["class"].endswith("Switch") and n["checked"] == "true")
    phone.shell(tap(switch))
    time.sleep(.5)
    phone.shell("input keyevent BACK")
    phone.wait("Hidden")
    phone.press("Back")
    phone.wait("App updates")
    expect(lambda: RING["foreground_clear"](phone), "Visible activity retained idle notification")
    print("PASS connection status hidden through Android settings", flush=True)


def private_messages(a, b):
    b.press("Back")
    b.wait("New message")
    b.press("Settings")
    b.wait("App updates")
    hide_connection_status(b)
    home(b)
    # Verify after the Friends helper's normal foreground grace period.
    time.sleep(23)
    assert RING["idle"](b), "Hiding the status stopped the direct listener"
    assert not active_records(b, "direct-listener"), "Hidden status still visible"
    first, second = unique("PrivOne"), unique("PrivTwo")
    send(a, first)
    expect(lambda: message_record(b, a.name, first) is not None,
           "No background notification with sender and first preview", 20)
    send(a, second)
    expect(lambda: message_record(b, a.name, first, second) is not None,
           "Latest notification omitted the recent messages from the same conversation", 20)
    records = messages(b)
    assert len(records) == 1 and "GROUP_SUMMARY" not in records[0].splitlines()[0], records
    assert GROUP not in records[0].splitlines()[0], "A single thread was grouped under an app summary key"
    assert all(marker in records[0] for marker in ("MessagingStyle", "vis=PRIVATE")), records[0]
    assert APP not in focus(b)
    print("PASS grouped private previews in one MessagingStyle card while receiver stays on Home", flush=True)

    shade(b)
    b.press(second)
    conversation = b.wait("Direct voice call")
    assert find(conversation, a.name) and find(conversation, second)
    expect(lambda: not messages(b), "Opening the conversation left its stale notification")
    print("PASS tapping the system card opened the correct conversation from Settings", flush=True)

    foreground = unique("Foreground")
    send(a, foreground)
    b.wait(foreground, 20)
    time.sleep(1.5)
    assert not messages(b), "Message in the open conversation posted a system alert"
    print("PASS active conversation suppressed its notification", flush=True)

    b.press("Back")
    b.wait("New message")
    home(b)
    incoming = unique("ReplyTo")
    send(a, incoming)
    expect(lambda: message_record(b, incoming) is not None, "No message to reply to", 20)
    response = unique("Inline")
    reply(b, response)
    a.wait(response, 25)
    assert APP not in focus(b), "Inline Reply opened the receiver app"
    expect(lambda: not messages(b), "Inline Reply left a stale notification")
    print("PASS RemoteInput Reply reached the correct peer without opening the app", flush=True)

    incoming = unique("ReadMe")
    send(a, incoming)
    expect(lambda: message_record(b, incoming) is not None, "No message for Mark as read", 20)
    message_action(b, "Mark as read")
    collapse(b)
    expect(lambda: not messages(b), "Mark as read left a stale notification")
    assert APP not in focus(b), "Mark as read opened the receiver app"
    b.start()
    inbox = inbox_preview(b, incoming)
    assert not thread_unread(inbox, a.name), "Mark as read left the chat unread"
    print("PASS Mark as read withdrew the card and cleared the unread indicator", flush=True)
    private_dismiss(a, b)


def private_dismiss(a, b):
    home(b)
    dismissible = unique("Dismiss")
    send(a, dismissible)
    expect(lambda: message_record(b, dismissible) is not None, "No message to dismiss", 20)
    shade(b)
    node = find(b.wait(dismissible), dismissible)
    left, top, right, bottom = bounds(node)
    b.shell(f"input swipe {(left + right) // 2} {(top + bottom) // 2} 715 {(top + bottom) // 2} 350")
    expect(lambda: not messages(b), "Android swipe failed to dismiss the message card")
    collapse(b)
    time.sleep(1.5)
    assert not messages(b), "Dismissed card reappeared without a new message"
    print("PASS Android swipe dismissed the card without reposting it", flush=True)

    b.start()
    inbox = inbox_preview(b, dismissible)
    assert thread_unread(inbox, a.name), "Dismissing an Android card also marked the chat read"
    open_private(b, a)


def group_messages(a, b, c):
    # Private-message checks can outlast the original Nearby visibility window.
    if find(c.screen(), "Stop"):
        c.press("Stop")
    c.press("Show for 5 min")
    LAN["make_group"](a, b, c)
    group_alerts(a, b)


def group_alerts(a, b):
    b.press("Back")
    b.wait("New message")
    b.press("Settings")
    b.wait("App updates")
    home(b)
    group_body, private_body = unique("Group"), unique("Direct")
    send(a, group_body, group=True)
    expect(lambda: message_record(b, "LANRoom", group_body) is not None,
           "Group conversation didn't post its own alert", 20)
    open_private(a, b)
    send(a, private_body)
    expect(lambda: message_record(b, private_body) is not None and len(messages(b)) == 3,
           "Two unread conversations didn't produce two child cards and one group summary", 20)
    records = messages(b)
    assert all(GROUP in record for record in records), records
    assert sum("GROUP_SUMMARY" in record.splitlines()[0] for record in records) == 1, records
    print("PASS group and private conversations produced separate cards plus one summary", flush=True)

    # Opening a notification is only meaningful if the app was on a different route.
    shade(b)
    if not find(b.screen(), group_body):
        expand = next((node for node in b.screen() if node["resource-id"].endswith("/expand_button")
                       and node["package"] == "com.android.systemui"), None)
        if expand:
            b.shell(tap(expand))
    b.press(group_body)
    opened = b.wait(group_body)
    assert find(opened, "LANRoom") and find(opened, "Group details"), "Group card opened the wrong route"
    def only_private_remains():
        remaining = messages(b)
        return (len(remaining) == 1 and private_body in remaining[0]
                and group_body not in remaining[0] and GROUP not in remaining[0].splitlines()[0])

    expect(only_private_remains, "Opening the group dismissed a different chat or left a stale group card")
    print("PASS group tap opened the correct group and preserved the private conversation alert", flush=True)
    open_private(b, a)
    expect(lambda: not messages(b), "Reading the private chat did not remove the remaining card")


def locked_privacy(a, b):
    private = unique("LockPreview")
    assert RING["locked"](b), "Receiver must remain behind its secure keyguard"
    send(a, private)
    expect(lambda: message_record(b, private) is not None, "Locked receiver did not receive message", 20)
    report = message_record(b, private)
    public = report.split("publicNotification=", 1)[-1].split("stats=", 1)[0]
    assert private not in public and a.name not in public, "Public notification includes private preview data"
    b.shell("input keyevent KEYCODE_WAKEUP")
    expect(lambda: RING["locked"](b), "Incoming message bypassed the secure keyguard")
    assert all(private not in node["text"] + node["content-desc"]
               and a.name not in node["text"] + node["content-desc"] for node in b.screen()),         "Locked screen exposed the sender or message preview"
    print("PASS secure lock screen kept the sender and message text private", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--apk", type=Path, default=APK, help="signed preview APK")
    parser.add_argument("serials", nargs="+")
    args = parser.parse_args()
    serials = args.serials
    if not __debug__ or len(serials) not in (2, 3) or len(set(serials)) != len(serials):
        parser.error("Use two or three distinct fresh szlan emulators")
    apk = args.apk.resolve()
    if not apk.is_file():
        parser.error(f"Preview APK does not exist: {apk}")
    suffix = uuid.uuid4().hex[:4]
    a, b = [Phone(serial, name + suffix) for serial, name in zip(serials, ("Alpha", "Bravo"))]
    c = Phone(serials[2], "Charlie" + suffix) if len(serials) == 3 else None
    assert "secure=true" in b.shell("dumpsys window policy"), "Set a PIN on the disposable receiver first"
    print("APK", hashlib.sha256(apk.read_bytes()).hexdigest(), flush=True)
    if c:
        c.setup(apk)
    LAN["pair"](a, b, c, apk)
    b.shell(f"cmd appops set {APP} USE_FULL_SCREEN_INTENT allow")
    LAN["call"](a, b)
    private_messages(a, b)
    if c:
        group_messages(a, b, c)
    RING["background"](a, b)
    RING["lockscreen"](a, b)
    locked_privacy(a, b)


if __name__ == "__main__":
    main()
