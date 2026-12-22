#!/usr/bin/env python3
"""Build a locally provisioned development IPA. Connect only with explicit --install UDID."""
import argparse
import datetime
import hashlib
import os
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile

from configure import GROUP, GROUPS, generate

ROOT = Path(__file__).resolve().parent
APP = "app.shenzhen.messenger"
OUT = ROOT / "DerivedData" / "Device"
EXT = APP + ".ScreenBroadcast"
def output(*command):
    return subprocess.check_output(command)
def read_profile(p):
    return plistlib.loads(output("security","cms","-D","-i",str(p)))
def available_profiles(udid=None):
    identities = output("security","find-identity","-v","-p","codesigning").decode()
    for location in ("Library/Developer/Xcode/UserData/Provisioning Profiles", "Library/MobileDevice/Provisioning Profiles"):
        for path in (Path.home() / location).glob("*.mobileprovision"):
            try:
                p = read_profile(path)
            except (subprocess.CalledProcessError, plistlib.InvalidFileException):
                continue
            ent = p.get("Entitlements", {})
            if not ent.get("get-task-allow") or "iOS" not in p.get("Platform", []):
                continue
            if not p.get("ProvisionedDevices") or (udid and udid not in p["ProvisionedDevices"]):
                continue
            if p["ExpirationDate"] <= datetime.datetime.now(datetime.timezone.utc).replace(tzinfo=None):
                continue
            p["identities"] = {digest for cert in p["DeveloperCertificates"]
                               if (digest := hashlib.sha1(cert).hexdigest().upper()) in identities}
            if p["identities"]:
                yield p

def select_profiles(profiles, broadcast="auto", push="auto"):
    """Require explicit, matching App Group memberships and a common usable certificate."""
    profiles = list(profiles)
    def covers(profile, app):
        return profile["Entitlements"].get("application-identifier") == profile["ApplicationIdentifierPrefix"][0]+"."+app
    def group(profile):
        return GROUP in profile["Entitlements"].get(GROUPS, [])
    candidates = []
    for app in profiles:
        exact = covers(app,APP)
        pattern = app["Entitlements"].get("application-identifier","").partition(".")[2]
        if not exact and not (pattern.endswith("*") and APP.startswith(pattern[:-1])):
            continue
        wake = exact and push != "off" and app["Entitlements"].get("aps-environment") == "development"
        if push == "on" and not wake:
            continue
        extensions = []
        if broadcast != "off" and exact and group(app):
            extensions = [p for p in profiles if covers(p,EXT) and group(p)
                          and p["TeamIdentifier"] == app["TeamIdentifier"]
                          and p["ApplicationIdentifierPrefix"] == app["ApplicationIdentifierPrefix"]
                          and p["identities"] & app["identities"]
                          and set(p["ProvisionedDevices"]) & set(app["ProvisionedDevices"])]
        if not extensions and broadcast == "on":
            continue
        ext = max(extensions,key=lambda p:p["ExpirationDate"],default=None)
        score = (exact, bool(ext), wake, app["ExpirationDate"], app["UUID"])
        candidates.append((score,app,ext,"development" if wake else None))
    if not candidates:
        sys.exit("No matching local development profiles for this app, device and requested capabilities.")
    return max(candidates,key=lambda row:row[0])[1:]

def verify(path, profile, identifier, broadcast, push):
    if read_profile(path/"embedded.mobileprovision")["UUID"] != profile["UUID"]:
        sys.exit("Unexpected provisioning profile.")
    ent = plistlib.loads(output("codesign","-d","--entitlements","-","--xml",str(path)))
    if ent["application-identifier"] != profile["ApplicationIdentifierPrefix"][0]+"."+identifier:
        sys.exit("Unexpected signed app ID.")
    if not ent.get("get-task-allow") or ent.get("aps-environment") != push:
        sys.exit("Unexpected development or push entitlements.")
    if set(ent.get(GROUPS,[])) != ({GROUP} if broadcast else set()):
        sys.exit("Unexpected App Group entitlements.")

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--install", metavar="UDID", help="install on this registered iPhone after signing")
    parser.add_argument("--broadcast", choices=["auto","on","off"], default="auto", help="require, omit or auto-detect screen sharing profiles")
    parser.add_argument("--push", choices=["auto","on","off"], default="auto", help="require, omit or auto-detect development APNs")
    args=parser.parse_args()
    os.chdir(ROOT)
    profile,extension,push = select_profiles(available_profiles(args.install),args.broadcast,args.push)
    broadcast = extension is not None
    print("Screen sharing:", "entire screen and app" if broadcast else "app only", "APNs:", push or "off")
    devices = set(profile["ProvisionedDevices"])
    expires = profile["ExpirationDate"]
    if extension:
        devices &= set(extension["ProvisionedDevices"])
        expires = min(expires,extension["ExpirationDate"])
    derived = OUT / (("Screen" if broadcast else "") + ("Push" if push else ""))
    OUT.mkdir(parents=True,exist_ok=True)
    subprocess.run(["./bridge.sh"],env=dict(os.environ,RUST_TARGET="aarch64-apple-ios",LOCAL_ONLY="0"),check=True)
    subprocess.run([sys.executable,"prepare.py"],check=True)
    generate(broadcast,push,profile,extension)
    subprocess.run(["xcodebuild","-quiet","-project","SZMessenger.xcodeproj","-scheme","SZMessenger",
                    "-configuration","Debug","-derivedDataPath",str(derived),"-destination","generic/platform=iOS",
                    "ARCHS=arm64",
                    "DEVELOPMENT_TEAM="+profile["TeamIdentifier"][0],"build"],check=True)
    app=derived / "Build/Products/Debug-iphoneos/SZMessenger.app"
    verify(app,profile,APP,broadcast,push)
    plugin = app / "PlugIns" / "ScreenBroadcast.appex"
    if broadcast:
        verify(plugin,extension,EXT,True,None)
    elif plugin.exists():
        sys.exit("Unrequested screen broadcast extension.")
    subprocess.run(["codesign","--verify","--deep","--strict",str(app)],check=True)
    if not (app/"friends-id-words-v1.txt").is_file():
        sys.exit("Missing Friends ID dictionary.")
    with tempfile.TemporaryDirectory(dir=OUT) as tmp:
        folder=Path(tmp)/"Payload"
        folder.mkdir()
        subprocess.run(["ditto",str(app),str(folder/app.name)],check=True)
        package=Path(tmp)/"SZChat-development.ipa"
        subprocess.run(["ditto","-c","-k","--keepParent",str(folder),str(package)],check=True)
        package.chmod(0o600)
        package.replace(OUT/package.name)
    print("Verified private development IPA", OUT/package.name)
    print("Valid through",expires.date(),"for",len(devices),"registered devices")
    if args.install:
        subprocess.run(["xcrun","devicectl","device","install","app","--device",args.install,str(app)],check=True)
if __name__ == "__main__":
    main()
