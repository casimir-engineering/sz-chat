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

ROOT = Path(__file__).resolve().parent
APP = "app.shenzhen.messenger"
OUT = ROOT / "DerivedData" / "Device"
def output(*command):
    return subprocess.check_output(command)
def read_profile(p):
    return plistlib.loads(output("security","cms","-D","-i",str(p)))
def choose_profile(udid=None):
    identities = output("security","find-identity","-v","-p","codesigning").decode()
    candidates = []
    for location in ("Library/Developer/Xcode/UserData/Provisioning Profiles", "Library/MobileDevice/Provisioning Profiles"):
        for path in (Path.home() / location).glob("*.mobileprovision"):
            try:
                p = read_profile(path)
            except (subprocess.CalledProcessError, plistlib.InvalidFileException):
                continue
            ent = p["Entitlements"]
            if not ent.get("get-task-allow") or "iOS" not in p.get("Platform", []):
                continue
            if udid and udid not in p.get("ProvisionedDevices", []):
                continue
            if p["ExpirationDate"] <= datetime.datetime.now(datetime.timezone.utc).replace(tzinfo=None):
                continue
            pattern = ent["application-identifier"].split(".",1)[1]
            if pattern != APP and not (pattern.endswith("*") and APP.startswith(pattern[:-1])):
                continue
            if not any(hashlib.sha1(cert).hexdigest().upper() in identities for cert in p["DeveloperCertificates"]):
                continue
            candidates.append((int(pattern==APP),p["ExpirationDate"],p["UUID"],p))
    if not candidates:
        sys.exit("No valid local iOS development profile and signing identity cover this app and device.")
    return max(candidates, key=lambda x:x[:3])[3]

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--install", metavar="UDID", help="install on this registered iPhone after signing")
    args=parser.parse_args()
    os.chdir(ROOT)
    profile=choose_profile(args.install)
    subprocess.run(["./bridge.sh"],env=dict(os.environ,RUST_TARGET="aarch64-apple-ios",LOCAL_ONLY="0"),check=True)
    subprocess.run([sys.executable,"prepare.py"],check=True)
    subprocess.run(["xcodegen","generate"],check=True)
    subprocess.run(["xcodebuild","-quiet","-project","SZMessenger.xcodeproj","-scheme","SZMessenger",
                    "-configuration","Debug","-derivedDataPath",str(OUT),"-destination","generic/platform=iOS",
                    "ARCHS=arm64","CODE_SIGN_STYLE=Automatic","CODE_SIGN_IDENTITY=Apple Development",
                    "DEVELOPMENT_TEAM="+profile["TeamIdentifier"][0],"build"],check=True)
    app=OUT / "Build/Products/Debug-iphoneos/SZMessenger.app"
    embedded=read_profile(app/"embedded.mobileprovision")
    if embedded["UUID"] != profile["UUID"]:
        sys.exit("Unexpected provisioning profile.")
    entitlements=plistlib.loads(output("codesign","-d","--entitlements","-","--xml",str(app)))
    if entitlements["application-identifier"] != profile["ApplicationIdentifierPrefix"][0]+"."+APP:
        sys.exit("Unexpected signed app ID.")
    if not entitlements.get("get-task-allow"):
        sys.exit("Expected a development build.")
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
    print("Valid through",profile["ExpirationDate"].date(),"for",len(profile["ProvisionedDevices"]),"registered devices")
    if args.install:
        subprocess.run(["xcrun","devicectl","device","install","app","--device",args.install,str(app)],check=True)
if __name__ == "__main__":
    main()
