"""Verify Nearby pairing, LAN delivery and recorded paths on two or three new iOS simulators."""

import argparse
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
APP = "app.shenzhen.messenger.localpair"


def simctl(*args):
    return subprocess.check_output(["xcrun", "simctl", *args], text=True).strip()


def build(out):
    # Compile an offline bridge every time. The installed app and its bundle ID stay untouched.
    subprocess.run(["./bridge.sh"], cwd=ROOT, check=True,
                   env={**os.environ, "LOCAL_ONLY": "1", "RUST_TARGET": "aarch64-apple-ios-sim"})
    for folder in ["Generated", "Sources", "UITests"]:
        shutil.copytree(ROOT / folder, out / folder)
    (out / "Bridge").symlink_to(ROOT / "Bridge")
    for source in ["Pair.swift", "Delivery.swift"]:
        shutil.copy(HERE / source, out / "Sources")
    service = "_sz" + secrets.token_hex(5) + "._tcp"
    for name in ["project.yml", "Simulator.entitlements"]:
        text = (ROOT / name).read_text().replace("app.shenzhen.messenger", APP)
        (out / name).write_text(text.replace("_szfriends._tcp", service))

    def change(name, old, new, count=1):
        path = out / name
        source = path.read_text()
        if source.count(old) != count:
            raise RuntimeError(f"Check simulator integration in {name}")
        path.write_text(source.replace(old, new))

    # Give this pair its own Bonjour namespace. Leave stream setup and crypto alone.
    change("Generated/NearbyPlugin.swift", "args.serviceType", f'"{service}"', 2)
    change("Generated/NearbyPlugin.swift", "BluetoothRadio.permission", '"denied"')
    hook = "core.sceneChanged(active: phase == .active)"
    change("Sources/Messenger.swift", hook, hook + "\n                if phase == .active { Pair.start() }")
    subprocess.run(["xcodegen", "generate"], cwd=out, check=True)
    subprocess.run([
        "xcodebuild", "-quiet", "-project", "SZMessenger.xcodeproj", "-scheme", "SZMessenger",
        "-configuration", "Debug", "-derivedDataPath", "DerivedData", "-destination",
        "generic/platform=iOS Simulator", "ARCHS=arm64", "CODE_SIGNING_ALLOWED=NO",
        "SWIFT_ACTIVE_COMPILATION_CONDITIONS=$(inherited) LOCAL_ONLY", "build"
    ], cwd=out, check=True)
    return out / "DerivedData/Build/Products/Debug-iphonesimulator/SZMessenger.app"


class Peer:
    def __init__(self, device, app, name):
        self.name = name
        # SpringBoard can be ready before installcoordinationd. Retry only
        # the fresh app install, never account setup or a network assertion.
        for attempt in range(3):
            try:
                simctl("install", device, str(app))
                break
            except subprocess.CalledProcessError:
                if attempt == 2:
                    raise
                time.sleep(3 * (attempt + 1))
        simctl("launch", device, APP, "-messageSounds", "NO")
        self.base = Path(simctl("get_app_container", device, APP, "data")) / "tmp"
        self.wait(lambda s: s["ready"])
        self.send("name", self.name)
        self.send("debug", "yes")
        self.send("near")

    def wait(self, condition, seconds=35):
        deadline = time.monotonic() + seconds
        status = self.base / "pair-out"
        value = {}
        while time.monotonic() < deadline:
            if status.exists():
                value = json.loads(status.read_text())
                if condition(value):
                    return value
            time.sleep(0.1)
        # No names, IDs, comparison codes or message content in failure reports.
        progress = {k: len(value.get(k, [])) for k in ("peers", "rows", "messages")}
        progress.update({k: value.get(k) for k in ("ready", "canSend", "groups", "groupState", "unread")})
        raise TimeoutError(f"{self.name} did not reach the expected state {progress}")

    def send(self, op, value=""):
        token = secrets.token_hex(8)
        draft = self.base / "pair-tmp"
        draft.write_text(json.dumps(dict(op=op, value=value, token=token)))
        draft.rename(self.base / "pair-in")
        result = self.wait(lambda s: s["last"] == token)["result"]
        if "error" in result:
            raise RuntimeError(f"{self.name} {op} failed: {result['error']}")
        return result


def pair(a, b):
    a.send("show")
    b.wait(lambda s: a.name in s["peers"])
    b.send("ask", a.name)
    for peer, other in [(a, b), (b, a)]:
        peer.wait(lambda s: other.name in s["rows"])
        peer.send("open", other.name)
    codes = [peer.wait(lambda s: s["code"])["code"] for peer in [a, b]]
    if not codes[0] or codes[0] != codes[1]:
        raise RuntimeError("Nearby comparison codes did not match")
    a.send("accept", codes[0])
    a.send("hide")
    for peer in [a, b]:
        peer.wait(lambda s: s["canSend"])


def check(a, b):
    pair(a, b)
    expected = {"route": "Local network", "hops": 1, "forwarded": False}
    b.send("quiet")
    for source, destination in [(a, b), (b, a)]:
        text = "PairTest-" + secrets.token_hex(8)
        source.send("send", text)
        destination.wait(lambda s: text in s["messages"])
        for peer in [source, destination]:
            path = peer.send("info", text)
            if path != expected:
                raise RuntimeError(f"Unexpected LAN delivery facts {path}")
    for peer in [a, b]:
        peer.send("debug", "no")
        path = peer.send("info", text)
        if path != expected:
            raise RuntimeError("Changing Debug mode altered the private route facts")
    if b.send("alerts")["alerts"] != 0:
        raise RuntimeError("A focused conversation produced an alert")
    b.send("close")
    text = "PairTest-" + secrets.token_hex(8)
    a.send("send", text)
    deadline = time.monotonic() + 12
    while not b.send("alerts")["alerts"]:
        if time.monotonic() > deadline:
            raise TimeoutError("Missing local alert")
    if b.send("alerts") != {"alerts": 1, "private": True}:
        raise RuntimeError("Unexpected local notification content")
    b.send("open", a.name)
    b.wait(lambda s: text in s["messages"])
    if b.send("alerts")["alerts"] != 0:
        raise RuntimeError("Opening the conversation did not withdraw its alert")
    print("Nearby pairing, two-way messaging, route facts, debug privacy and local alerts passed")


def plugin_check(source, client):
    client.send("close")
    for name in ["desk", "notes"]:
        source.send("appEvent", name)
    client.wait(lambda s: s["apps"] == 2)
    for n, name in enumerate(["desk", "notes"], 1):
        client.send("appLink", name)
        client.wait(lambda s: s["linked"] == n and s["appUnread"] == n)
    for n, name in enumerate(["desk", "notes"], 1):
        client.send("appRead", name)
        client.wait(lambda s: s["appUnread"] == 2 - n)
    client.send("appReply", "desk")
    deadline = time.monotonic() + 15
    while not source.send("appInbox", "desk")["exact"]:
        if time.monotonic() > deadline:
            raise TimeoutError("No exact plugin reply received")
    if source.send("appInbox", "notes")["count"]:
        raise RuntimeError("Wrong app received the reply")
    client.send("appUnlink", "desk")
    client.wait(lambda s: s["linked"] == 1)
    client.send("appUnlink", "notes")
    client.wait(lambda s: s["linked"] == 0 and s["apps"] == 2)
    print("Two apps with identical title and thread ID, scoped search, agent exclusion, unread, reply and unlink passed")


def group_check(owner, author, reader):
    owner.send("close")
    owner.send("near")
    pair(reader, owner)
    owner.send("create")
    for peer in [owner, author, reader]:
        peer.wait(lambda s: s["groups"] == 1)
        peer.send("room")
    for guest in [reader, author]:
        guest.wait(lambda s: s["groupState"] == "invited")
        guest.send("join")
        guest.wait(lambda s: s["groupState"] == "active" and s["canSend"])
    owner.wait(lambda s: s["audience"] == "3 of 3 joined")
    reader.send("close")
    reader.send("quiet")
    text = "PairTest-" + secrets.token_hex(8)
    author.send("post", text)
    owner.wait(lambda s: text in s["messages"])
    reader.wait(lambda s: s["unread"] == 1)
    deadline = time.monotonic() + 12
    while not reader.send("groupAlert")["alerts"]:
        if time.monotonic() > deadline:
            raise TimeoutError("Missing group alert with sealed history cursor")
    if reader.send("groupAlert") != {"alerts": 1, "private": True}:
        raise RuntimeError("Unexpected group notification or wrong cursor")
    reader.send("room")
    reader.wait(lambda s: text in s["messages"])
    received = reader.send("info", text)
    expected = {"route": "Local network", "hops": -1, "forwarded": True}
    if received != expected:
        raise RuntimeError(f"Unexpected forwarded delivery facts {received}")
    reader.send("debug", "no")
    if reader.send("info", text) != expected:
        raise RuntimeError("Changing Debug mode altered forwarded delivery facts")
    print("Creator-forwarded signed post verified, final link only, encrypted alert cursor, debug privacy")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--plugins", action="store_true", help="Test two isolated app sources over LAN")
    parser.add_argument("--group", action="store_true", help="Test creator-forwarded messages on three simulators")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="sz-pair-") as workspace:
        app = build(Path(workspace))
        devices = []
        try:
            def boot(device):
                simctl("boot", device)
                simctl("bootstatus", device)

            # Migrate a blank first-boot image once. All clones precede app
            # installation so identities and local storage remain independent.
            blank = simctl("create", "SZ Chat Local Pair A",
                           os.environ.get("SZ_PAIR_DEVICE", "com.apple.CoreSimulator.SimDeviceType.iPhone-17-Pro"))
            devices.append(blank)
            boot(blank)
            simctl("shutdown", blank)
            for suffix in ("BC" if args.group else "B"):
                devices.append(simctl("clone", blank, "SZ Chat Local Pair " + suffix))

            def start(index):
                suffix = "ABC"[index]
                print("Starting test peer " + suffix)
                boot(devices[index])
                return Peer(devices[index], app, "PairTest" + suffix)

            a, b = start(0), start(1)
            check(a, b)
            if args.plugins:
                plugin_check(a, b)
            if args.group:
                group_check(a, b, start(2))
        finally:
            for device in devices:
                subprocess.run(["xcrun", "simctl", "shutdown", device], check=False)
                subprocess.run(["xcrun", "simctl", "delete", device], check=False)


if __name__ == "__main__":
    main()
