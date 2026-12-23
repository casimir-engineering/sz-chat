#!/usr/bin/env python3
"""Update an existing SZ Chat development install from device.py's local IPA.

Run once or add --watch to check each newly staged build in this foreground
process. Exit with Ctrl-C. Any ambiguity stops the run. No first installs.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import time
import uuid
import zipfile

import device

PACKAGE = device.OUT / "SZChat-development.ipa"


class Refused(Exception):
    pass


def require(condition, reason):
    if not condition:
        raise Refused(reason)


def build(value):
    require(isinstance(value, str) and re.fullmatch(r"[0-9]{1,18}", value), "Expected a numeric build.")
    return int(value)


def stage(root, udid):
    # device.py publishes by atomic replacement. Pin that exact file and validate
    # the extracted copy used for installation, never the changing Xcode build tree.
    archive = root / "build.ipa"
    with os.fdopen(os.open(PACKAGE, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as source:
        info = os.fstat(source.fileno())
        require(stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid() and not info.st_mode & 0o077,
                "Expected a private IPA staged by device.py.")
        with archive.open("xb") as target:
            shutil.copyfileobj(source, target)
    with zipfile.ZipFile(archive) as package:
        for entry in package.infolist():
            path = Path(entry.filename)
            require(path.parts and path.parts[0] == "Payload" and ".." not in path.parts
                    and not stat.S_ISLNK(entry.external_attr >> 16), "Unexpected IPA entry.")
    device.output("ditto", "-x", "-k", str(archive), str(root))
    app = root / "Payload" / "SZMessenger.app"
    require(list(app.parent.iterdir()) == [app] and (app / "friends-id-words-v1.txt").is_file(),
            "Expected a single SZ Chat app.")
    plugin = app / "PlugIns" / "ScreenBroadcast.appex"
    broadcast = plugin.is_dir()
    require(list(plugin.parent.glob("*")) == ([plugin] if broadcast else []), "Unexpected app extension.")
    device.output("codesign", "--verify", "--deep", "--strict", str(app))
    profiles = list(device.available_profiles(udid))
    signer = None
    for bundle, identifier in [(app, device.APP)] + ([(plugin, device.EXT)] if broadcast else []):
        manifest = plistlib.loads((bundle / "Info.plist").read_bytes())
        require(manifest["CFBundleIdentifier"] == identifier, "Unexpected bundle.")
        version = build(manifest["CFBundleVersion"])
        embedded = device.read_profile(bundle / "embedded.mobileprovision")
        local = next((p for p in profiles if {k: v for k, v in p.items() if k != "identities"} == embedded), None)
        require(local and udid in local["ProvisionedDevices"], "No matching local development profile for this iPhone.")
        prefix = root / identifier
        ent = plistlib.loads(device.output("codesign", "-d", "--extract-certificates=" + str(prefix),
                                           "--entitlements", "-", "--xml", str(bundle)))
        # Match the Keychain identity format used by device.available_profiles.
        identity = hashlib.sha1(Path(str(prefix) + "0").read_bytes()).hexdigest().upper()
        require(identity in local["identities"] and signer in (None, identity), "Unexpected development signer.")
        signer = identity
        if bundle == app:
            number, team = version, local["TeamIdentifier"][0]
        require(number == version and local["TeamIdentifier"] == [team], "Mismatched extension build or team.")
        push = ent.get("aps-environment")
        require(push is None or (bundle == app and push == "development"
                and local["Entitlements"].get("aps-environment") == push), "Unexpected push entitlement.")
        device.verify(bundle, local, identifier, broadcast, push)
    return app, number, team


def ctl(*args):
    with tempfile.TemporaryDirectory() as tmp:
        output = Path(tmp) / "result.json"
        subprocess.run(["xcrun", "devicectl", *args, "--quiet", "--timeout", "90", "--json-output", str(output)],
                       check=True, timeout=100, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        data = json.loads(output.read_bytes())
        require(data["info"]["outcome"] == "success", "Device command failed.")
        return data["result"]


def paired(udid):
    devices = ctl("list", "devices")["devices"]
    def field(row, section, key):
        # Newer CoreDevice versions nest properties. Reject conflicting aliases.
        old = row.get(section + "Properties", {}).get(key)
        new = row.get("properties", {}).get(section, {}).get(key)
        require(old is None or new is None or old == new, "Conflicting device properties.")
        return old if new is None else new

    matches = [d for d in devices if field(d, "hardware", "udid") == udid]
    require(len(matches) == 1, "Expected one iPhone with the requested UDID.")
    phone = matches[0]
    require(field(phone, "hardware", "platform") == "iOS" and field(phone, "hardware", "deviceType") == "iPhone"
            and field(phone, "hardware", "reality") == "physical" and field(phone, "connection", "pairingState") == "paired",
            "Expected a paired physical iPhone.")
    identifier = phone["identifier"]
    require(str(uuid.UUID(identifier)) == identifier.lower() and
            sum(d["identifier"] == identifier for d in devices) == 1, "Ambiguous device identifier.")
    return identifier


def installed(identifier, team):
    # devicectl explicitly excludes non-development apps with this filter.
    apps = ctl("device", "info", "apps", "--device", identifier, "--no-include-default-apps",
               "--bundle-id", device.APP)["apps"]
    require(len(apps) == 1 and apps[0]["bundleIdentifier"] == device.APP, "Expected one existing SZ Chat development app.")
    row = apps[0]
    require(row.get("isDeveloperApp", True) is True and row.get("developerApp", True) is True
            and not row.get("appClip") and row.get("teamIdentifier", team) == team, "Unexpected installed app.")
    return build(row["bundleVersion"])


def update(udid):
    require(re.fullmatch(r"(?:[0-9A-Fa-f]{8}-[0-9A-Fa-f]{16}|[0-9A-Fa-f]{40})", udid), "Specify an iPhone UDID.")
    with tempfile.TemporaryDirectory() as tmp:
        app, candidate, team = stage(Path(tmp), udid)
        target = paired(udid)
        current = installed(target, team)
        if candidate <= current:
            return f"No update needed. Installed build {current}."
        ctl("device", "install", "app", "--device", target, str(app))
        require(paired(udid) == target and installed(target, team) == candidate,
                "Installation returned, but the expected new build could not be verified.")
        return f"Verified SZ Chat build {candidate} after updating from {current}."


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--udid", required=True, help="registered iPhone UDID")
    parser.add_argument("--watch", action="store_true", help="check for a new local IPA every minute")
    args = parser.parse_args()
    previous = None
    while True:
        info = PACKAGE.lstat()
        stamp = info.st_ino, info.st_mtime_ns, info.st_size
        if stamp != previous:
            print(update(args.udid), flush=True)
            previous = stamp
        if not args.watch:
            return
        time.sleep(60)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        sys.exit(130)
    except Refused as error:
        sys.exit(str(error))
    except (OSError, ValueError, TypeError, KeyError, AttributeError, plistlib.InvalidFileException,
            subprocess.SubprocessError, zipfile.BadZipFile):
        sys.exit("Update stopped. Check the private build, local signing profiles and iPhone connection.")
