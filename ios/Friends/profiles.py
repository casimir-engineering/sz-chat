#!/usr/bin/env python3
"""Make and install the two ad hoc profiles that adhoc.py signs with.

  --list                         iPhones and iPads registered with Apple
  --device NAME [--device NAME]  make both profiles for exactly these devices and install them on this Mac
  --add NAME UDID                register one more device first (Apple allows 100 per type and year)
  --dry-run                      with the others: say what would happen, change nothing

Nothing else on the developer account is touched. Older profiles stay there.
"""
import argparse
import base64
import datetime
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from adhoc import HOTSPOT, Refused, eligible, identities, output, read_profile, require, select_profiles
from configure import GROUP, GROUPS
from device import APP, EXT
from testflight import PROFILES, TEAM, Apple, fingerprint, settings

CERTIFICATE = "XSK6SPXGUT"
BUNDLES = {APP: "U9H77F5JTV", EXT: "UAVCAFJ4GZ"}
NEEDED = {APP: {"PUSH_NOTIFICATIONS", "HOT_SPOT", "APP_GROUPS"}, EXT: {"APP_GROUPS"}}
# Profiles with this name are this script's own, on this Mac and at Apple.
PREFIX = "SZ Chat ad hoc "


def devices(apple):
    return sorted((dict(d["attributes"], id=d["id"]) for d in apple.call("devices", limit=200)["data"]
                   if d["attributes"]["deviceClass"] in ("IPHONE", "IPAD")), key=lambda d: d["name"].casefold())


def plain(name):
    return " ".join(name.replace("’", "'").split()).casefold()


def line(device):
    off = "" if device["status"] == "ENABLED" else f"  ({device['status'].lower()})"
    return f"{device['name']}  –  {device.get('model') or device['deviceClass']}  –  ends in {device['udid'][-4:]}{off}"


def choose(known, names):
    """Each name must mean one enabled device. The last four characters of its ID work too, for equal names."""
    chosen = {}
    for name in names:
        found = [d for d in known if d["status"] == "ENABLED"
                 and plain(name) in (plain(d["name"]), d["udid"][-4:].casefold())]
        require(found, f"No registered device is called “{name}”. See --list.")
        require(len(found) == 1, f"Several devices match “{name}”. Use the last four characters instead:\n  "
                + "\n  ".join(map(line, found)))
        chosen[found[0]["id"]] = found[0]
    return chosen


def add(apple, known, name, udid, dry):
    require(re.fullmatch(r"[0-9A-Fa-f]{8}-[0-9A-Fa-f]{16}|[0-9a-f]{40}", udid),
            "That is not an iPhone's UDID (8 and 16 characters with a dash, or 40 characters).")
    same = next((d for d in known if d["udid"].casefold() == udid.casefold()), None)
    if same:
        print("Already registered:", line(same))
        return
    require(plain(name) not in {plain(d["name"]) for d in known}, f"Another device is already called “{name}”.")
    if dry:
        print(f"Would register {name}, ID ending in {udid[-4:]}")
        return
    made = apple.call("devices", {"data": {"type": "devices", "attributes": {
        "name": name, "platform": "IOS", "udid": udid}}})["data"]
    print("Registered:", line(made["attributes"]))


def ready(apple):
    """The fixed certificate and App IDs are still what this script expects. Reads only."""
    valid = {key: team for key, team in identities(
        output("security", "find-identity", "-v", "-p", "codesigning").decode()).items() if team == TEAM}
    content = apple.call("certificates/" + CERTIFICATE)["data"]["attributes"]["certificateContent"]
    require(fingerprint(base64.b64decode(content)) in valid,
            f"The private key of Apple's certificate {CERTIFICATE} is not in this Mac's login keychain.")
    for identifier, bundle in BUNDLES.items():
        about = apple.call("bundleIds/" + bundle)["data"]["attributes"]
        require(about["identifier"] == identifier and about["seedId"] == TEAM, f"{bundle} is not {identifier} of {TEAM}.")
        missing = NEEDED[identifier] - apple.capabilities(bundle)
        require(not missing, f"{identifier} lacks at Apple: {', '.join(sorted(missing))}")
    return valid


def existing(apple, wanted):
    """Active profiles of ours for exactly these devices, by App ID resource. A second run makes no second pair."""
    query = {"filter__profileType": "IOS_APP_ADHOC", "include": "bundleId,devices,certificates", "limit": 200,
             "limit__devices": 50}
    found = {}
    for p in apple.call("profiles", **query)["data"]:
        about, linked = p["attributes"], p["relationships"]
        if (about["name"].startswith(PREFIX) and about["profileState"] == "ACTIVE"
                and {d["id"] for d in linked["devices"].get("data", [])} == wanted
                and [c["id"] for c in linked["certificates"].get("data", [])] == [CERTIFICATE]):
            found[linked["bundleId"]["data"]["id"]] = about
    return found


def create(apple, identifier, wanted):
    name = f"{PREFIX}{identifier.rpartition('.')[2]} {datetime.datetime.now():%Y-%m-%d %H%M%S}"
    made = apple.call("profiles", {"data": {
        "type": "profiles", "attributes": {"name": name, "profileType": "IOS_APP_ADHOC"},
        "relationships": {"bundleId": {"data": {"type": "bundleIds", "id": BUNDLES[identifier]}},
                          "certificates": {"data": [{"type": "certificates", "id": CERTIFICATE}]},
                          "devices": {"data": [{"type": "devices", "id": i} for i in sorted(wanted)]}}}})
    print("Created at Apple:", name)
    return made["data"]["attributes"]


def install(made, valid, count):
    """Check both files as adhoc.py will, then replace this script's older ones on this Mac."""
    with tempfile.TemporaryDirectory() as tmp:
        checked = []
        for identifier, about in made.items():
            path = Path(tmp) / "one.mobileprovision"
            path.write_bytes(base64.b64decode(about["profileContent"]))
            profile = eligible(read_profile(path), valid)
            require(profile and len(profile["ProvisionedDevices"]) == count, f"Apple's profile for {identifier} is not usable.")
            require(GROUP in profile["Entitlements"].get(GROUPS, []), f"The profile for {identifier} lacks {GROUP}.")
            checked.append(profile)
        app, extension, push = select_profiles(checked, "on", "on")
        require(app["Entitlements"].get(HOTSPOT) is True, "The profile does not allow joining a hotspot.")
    PROFILES.mkdir(parents=True, exist_ok=True)
    # All profiles end with the certificate, so an older one left here could be picked instead of the new one.
    old = []
    for folder in {PROFILES, Path.home() / "Library/MobileDevice/Provisioning Profiles"}:
        for path in folder.glob("*.mobileprovision"):
            try:
                if read_profile(path)["Name"].startswith(PREFIX):
                    old.append(path)
            except (OSError, KeyError, ValueError, subprocess.CalledProcessError):
                continue
    for about in made.values():
        target = PROFILES / (about["uuid"] + ".mobileprovision")
        target.write_bytes(base64.b64decode(about["profileContent"]))
        target.chmod(0o600)
        old = [path for path in old if path != target]
    for path in old:
        path.unlink()
    print(f"Installed for {count} device{'s' if count > 1 else ''}, valid through",
          min(app["ExpirationDate"], extension["ExpirationDate"]).date())
    print("Next: python3 -B adhoc.py --check --push on --broadcast on")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--list", action="store_true")
    parser.add_argument("--add", nargs=2, metavar=("NAME", "UDID"))
    parser.add_argument("--device", action="append", metavar="NAME", default=[])
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()
    if not (args.list or args.add or args.device):
        parser.error("Choose --list, --add or --device")
    apple = Apple(settings())
    known = devices(apple)
    if args.list:
        print("\n".join(map(line, known)) or "No iPhone or iPad is registered.")
    if args.add:
        add(apple, known, *args.add, args.dry_run)
        if args.device and not args.dry_run:
            known = devices(apple)
    if not args.device:
        return
    chosen = choose(known, args.device)
    print("For:", *map(line, chosen.values()), sep="\n  ")
    valid = ready(apple)
    found = existing(apple, set(chosen))
    if args.dry_run:
        for identifier, bundle in BUNDLES.items():
            print(identifier, "–", "would reuse " + found[bundle]["name"] if bundle in found else "would create a profile")
        return
    install({identifier: found.get(bundle) or create(apple, identifier, set(chosen))
             for identifier, bundle in BUNDLES.items()}, valid, len(chosen))


if __name__ == "__main__":
    os.umask(0o077)
    try:
        main()
    except Refused as error:
        sys.exit(str(error))
    except subprocess.CalledProcessError as error:
        sys.exit("Stopped: " + Path(error.cmd[0]).name + " failed.")
