#!/usr/bin/env python3
"""Package a private, registered-device Release with existing manual profiles only."""
import argparse
import datetime
import hashlib
import os
from pathlib import Path
import plistlib
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import zipfile

from configure import GROUP, GROUPS, generate
from device import APP, EXT, ROOT

OUT = ROOT / "DerivedData" / "AdHoc"
PACKAGE = "SZChat-adhoc.ipa"
HOTSPOT = "com.apple.developer.networking.HotspotConfiguration"


class Refused(Exception):
    pass


def require(ok, message):
    if not ok:
        raise Refused(message)


def access_value(path):
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as f:
        info = os.fstat(f.fileno())
        require(stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid() and not info.st_mode & 0o077,
                "Use a private, owner-only access file.")
        raw = f.read(66)
    require(re.fullmatch(rb"[0-9a-f]{64}\n?", raw), "Expected 64 lowercase hexadecimal characters.")
    return raw[:64].decode("ascii")


def identities(output):
    """Match valid, private-key-backed Apple Distribution identities only."""
    return {fingerprint.upper(): team for fingerprint, team in re.findall(
        r'^\s*\d+\)\s+([A-Fa-f0-9]{40})\s+"Apple Distribution: [^"\n]+ \(([A-Z0-9]{10})\)"\s*$',
        output, re.MULTILINE)}


def now():
    return datetime.datetime.now(datetime.timezone.utc).replace(tzinfo=None)


def eligible(profile, valid):
    """Reject development, enterprise, store, managed and expired profiles before ranking."""
    try:
        ent = profile["Entitlements"]
        team, = profile["TeamIdentifier"]
        prefix, = profile["ApplicationIdentifierPrefix"]
        devices = profile["ProvisionedDevices"]
        if not (re.fullmatch(r"[A-Z0-9]{10}", team) and re.fullmatch(r"[A-Z0-9]{10}", prefix)
                and re.fullmatch(r"[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}", profile["UUID"])
                and isinstance(profile["Platform"], list) and "iOS" in profile["Platform"]
                and isinstance(devices, list) and devices and all(isinstance(d, str) and d.strip() for d in devices)
                and profile.get("ProvisionsAllDevices", False) is False
                and profile.get("IsXcodeManaged", False) is False
                and profile["CreationDate"] <= now() < profile["ExpirationDate"]
                and ent.get("get-task-allow") is False
                and ent.get("beta-reports-active", False) is False
                and ent.get("aps-environment") in (None, "production")
                and ent["com.apple.developer.team-identifier"] == team
                and ent["application-identifier"].startswith(prefix + ".")
                and isinstance(ent.get(GROUPS, []), list)):
            return None
        # security find-identity uses the certificate's SHA-1 fingerprint as its lookup key.
        found = {hashlib.sha1(cert).hexdigest().upper() for cert in profile["DeveloperCertificates"]}
        matches = {key for key in found if valid.get(key) == team}
        return dict(profile, identities=matches) if matches else None
    except (AttributeError, KeyError, TypeError, ValueError):
        return None


def output(*args):
    return subprocess.check_output(args, stderr=subprocess.DEVNULL)


def read_profile(path):
    return plistlib.loads(output("security", "cms", "-D", "-i", str(path)))


def available_profiles():
    valid = identities(output("security", "find-identity", "-v", "-p", "codesigning").decode())
    require(valid, "No valid Apple Distribution signing identity in the local Keychain.")
    for folder in ("Library/Developer/Xcode/UserData/Provisioning Profiles",
                   "Library/MobileDevice/Provisioning Profiles"):
        for path in (Path.home() / folder).glob("*.mobileprovision"):
            try:
                profile = eligible(read_profile(path), valid)
            except (OSError, subprocess.CalledProcessError, plistlib.InvalidFileException, ValueError):
                continue
            if profile:
                yield profile


def hotspot(profile, push):
    """Joining a friend's hotspot is signed in next to push, whenever the profile allows it."""
    return bool(push) and profile["Entitlements"].get(HOTSPOT) is True


def pattern(profile):
    return profile["Entitlements"]["application-identifier"].partition(".")[2]


def select_profiles(profiles, broadcast="auto", push="auto"):
    profiles = list(profiles)
    candidates = []
    for app in profiles:
        if pattern(app) != APP:
            continue
        ent = app["Entitlements"]
        wake = push != "off" and ent.get("aps-environment") == "production"
        if push == "on" and not wake:
            continue
        extensions = []
        if broadcast != "off" and GROUP in ent.get(GROUPS, []):
            extensions = [p for p in profiles if pattern(p) == EXT and GROUP in p["Entitlements"].get(GROUPS, [])
                          and p["TeamIdentifier"] == app["TeamIdentifier"]
                          and p["ApplicationIdentifierPrefix"] == app["ApplicationIdentifierPrefix"]
                          and p["identities"] & app["identities"]
                          and set(p["ProvisionedDevices"]) & set(app["ProvisionedDevices"])]
        if not extensions and broadcast == "on":
            continue
        ext = max(extensions, default=None, key=lambda p: p["ExpirationDate"])
        rank = (bool(ext), wake, hotspot(app, wake), app["ExpirationDate"], app["UUID"])
        candidates.append((rank, app, ext, "production" if wake else None))
    require(candidates, "No compatible local manual iOS ad hoc profiles for the requested capabilities.")
    return max(candidates, key=lambda row: row[0])[1:]


def stage(parent):
    """Keep ad hoc configuration, signing settings and intermediate products out of other builds."""
    work = parent / "ios" / "Friends"
    work.mkdir(parents=True)
    (parent / "stack").symlink_to(ROOT.parents[1] / "stack")
    (work.parent / "submodules").symlink_to(ROOT.parent / "submodules")
    (work / "Bridge").symlink_to(ROOT / "Bridge")
    for name in ("Sources", "UITests", "Broadcast"):
        shutil.copytree(ROOT / name, work / name)
    for name in ("project.yml", "project-broadcast.yml", "Simulator.entitlements", "prepare.py", "licenses.py", "GPL-2.0.txt", "icon.swift"):
        shutil.copyfile(ROOT / name, work / name)
    return work


def verify_bundle(bundle, profile, identifier, broadcast, push, certdir):
    embedded = read_profile(bundle / "embedded.mobileprovision")
    require(embedded == {k: v for k, v in profile.items() if k != "identities"} and
            embedded["ExpirationDate"] > now(), "Unexpected or expired embedded profile.")
    leaf = certdir / identifier
    ent = plistlib.loads(output("codesign", "-d", "--extract-certificates=" + str(leaf),
                               "--entitlements", "-", "--xml", str(bundle)))
    certificate = Path(str(leaf) + "0").read_bytes()
    signer = hashlib.sha1(certificate).hexdigest().upper()
    require(certificate in embedded["DeveloperCertificates"] and signer in profile["identities"],
            "Unexpected signing certificate.")
    require(ent["application-identifier"] == embedded["Entitlements"]["application-identifier"]
            == profile["ApplicationIdentifierPrefix"][0] + "." + identifier
            and ent["com.apple.developer.team-identifier"] == profile["TeamIdentifier"][0]
            and ent.get("get-task-allow", False) is False and ent.get("aps-environment") == push
            and set(ent.get(GROUPS, [])) == ({GROUP} if broadcast else set())
            and ent.get(HOTSPOT, False) is (identifier == APP and hotspot(profile, push)),
            "Unexpected distribution entitlements.")
    info = plistlib.loads((bundle / "Info.plist").read_bytes())
    require(info["CFBundleIdentifier"] == identifier and re.fullmatch("[1-9][0-9]*", info["CFBundleVersion"]),
            "Unexpected bundle ID or build.")
    return info, signer


def make_ipa(work, app):
    payload = work / "Payload"
    payload.mkdir()
    output("ditto", "--norsrc", "--noextattr", str(app), str(payload / app.name))
    archive = work / PACKAGE
    output("ditto", "--norsrc", "--noextattr", "-c", "-k", "--keepParent", str(payload), str(archive))
    archive.chmod(0o600)
    with zipfile.ZipFile(archive) as package:
        for entry in package.infolist():
            parts = Path(entry.filename).parts
            require(parts and parts[0] == "Payload" and ".." not in parts
                    and not any(part.startswith("._") for part in parts)
                    and not stat.S_ISLNK(entry.external_attr >> 16), "Unexpected ad hoc IPA entry.")
        require("Payload/SZMessenger.app/Info.plist" in package.namelist(), "Missing app manifest.")
    return archive


def package(work, profile, extension, push, access):
    app = work / "DerivedData/Build/Products/Release-iphoneos/SZMessenger.app"
    broadcast = extension is not None
    output("codesign", "--verify", "--deep", "--strict", "-R",
           "=anchor apple generic and certificate leaf[field.1.2.840.113635.100.6.1.4] exists", str(app))
    info, signer = verify_bundle(app, profile, APP, broadcast, push, work)
    modes = {"audio", "fetch"} | ({"voip", "remote-notification"} if push else set())
    require((app / "friends-id-words-v1.txt").is_file() and info["SZAdHocAccess"] == access
            and info.get("SZPushEnvironment") == push and set(info["UIBackgroundModes"]) == modes
            and info["BGTaskSchedulerPermittedIdentifiers"] == [APP + ".update"]
            and "szchat" in [s for t in info.get("CFBundleURLTypes", []) for s in t["CFBundleURLSchemes"]],
            "Unexpected packaged resources or update settings.")
    thanks = app / "ACKNOWLEDGEMENTS.txt"
    require(thanks.is_file() and "pinyin-data" in thanks.read_text(), "The acknowledgements are missing or older than the library.")
    plugin = app / "PlugIns" / "ScreenBroadcast.appex"
    require(list(plugin.parent.glob("*")) == ([plugin] if broadcast else []), "Unexpected app extensions.")
    if broadcast:
        other, cert = verify_bundle(plugin, extension, EXT, True, None, work)
        require(cert == signer and other["CFBundleVersion"] == info["CFBundleVersion"]
                and "SZAdHocAccess" not in other, "Unexpected broadcast extension.")
    make_ipa(work, app).replace(OUT / PACKAGE)
    print("Verified private ad hoc build", info["CFBundleVersion"], OUT / PACKAGE)


def build(profile, extension, push, access):
    OUT.mkdir(parents=True, exist_ok=True, mode=0o700)
    with tempfile.TemporaryDirectory(dir=OUT) as tmp:
        work = stage(Path(tmp))
        toolchain = Path(output("rustup", "which", "rustc").decode().strip()).parent
        env = dict(os.environ, PATH=str(toolchain) + os.pathsep + os.environ["PATH"],
                   IPHONEOS_DEPLOYMENT_TARGET="17.0", CARGO_TARGET_DIR=str(ROOT / "Bridge/target"))
        subprocess.run(["cargo", "build", "--locked", "--release", "--target", "aarch64-apple-ios",
                        "--config", "../../../stack/apps/pdf/portable/friends/core-rs/phone.toml"],
                       cwd=ROOT / "Bridge", env=env, check=True)
        subprocess.run([sys.executable, "-B", "prepare.py"], cwd=work, check=True)
        generate(bool(extension), push, profile, extension, adhoc_access=access, root=work)
        if hotspot(profile, push):
            path = work / "DerivedData/CallCapabilities.entitlements"
            path.write_bytes(plistlib.dumps(dict(plistlib.loads(path.read_bytes()), **{HOTSPOT: True})))
        # A private workspace and captured build output keep profile and access data off the console.
        subprocess.run(["xcodebuild", "-quiet", "-project", "SZMessenger.xcodeproj", "-scheme", "SZMessenger",
                        "-configuration", "Release", "-derivedDataPath", str(work / "DerivedData"),
                        "-destination", "generic/platform=iOS", "ARCHS=arm64",
                        "DEVELOPMENT_TEAM=" + profile["TeamIdentifier"][0], "build"],
                       cwd=work, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        package(work, profile, extension, push, access)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--access-file", type=Path)
    parser.add_argument("--check", action="store_true", help="Check local profile compatibility only")
    for option in ("--push", "--broadcast"):
        parser.add_argument(option, choices=["auto", "on", "off"], default="auto")
    args = parser.parse_args()
    if not args.check and not args.access_file:
        parser.error("Supply --access-file to build")
    access = access_value(args.access_file) if args.access_file else None
    app, extension, push = select_profiles(available_profiles(), args.broadcast, args.push)
    devices = set(app["ProvisionedDevices"])
    expiry = app["ExpirationDate"]
    if extension:
        devices.intersection_update(extension["ProvisionedDevices"])
        expiry = min(expiry, extension["ExpirationDate"])
    print("Manual ad hoc profile valid through", expiry.date(), "for", len(devices), "registered devices")
    print("Screen sharing:", "entire screen and app" if extension else "app only", "APNs:", push or "off",
          "Joining hotspots:", "on" if hotspot(app, push) else "off")
    if not args.check:
        build(app, extension, push, access)


if __name__ == "__main__":
    os.umask(0o077)
    try:
        main()
    except Refused as error:
        sys.exit(str(error))
    except subprocess.CalledProcessError as error:
        sys.exit("Ad hoc build failed during " + Path(error.cmd[0]).name + ".")
    except (OSError, ValueError, TypeError, KeyError, RuntimeError, plistlib.InvalidFileException, zipfile.BadZipFile):
        sys.exit("Unable to validate local ad hoc configuration or package.")
