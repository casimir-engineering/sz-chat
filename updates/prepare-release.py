#!/usr/bin/env python3
"""Check built SZ Chat clients and stage signed GitHub release assets."""

import argparse
import contextlib
import base64
import hashlib
import json
import mmap
import os
from pathlib import Path
import plistlib
import re
import runpy
import shutil
import struct
import subprocess
import sys
import tempfile
import time
from zipfile import BadZipFile, ZipFile

from deltas import together
from package_release import check_public_key, files, openssl, prepare, verify

ROOT = Path(__file__).resolve().parents[1]
ANDROID = ROOT / "android/TMessagesProj_AppFriends"
LIBRARY = "lib/arm64-v8a/libszfriends_android.so"
MAC = ROOT / "desktop/SZChat"
MAC_OUTPUT = ROOT / "desktop/out/szchat"
DIST = ROOT / "dist/0.5"
# The name of the notarytool sign-in in this Mac's keychain, the same as Raph's other apps use.
NOTARY_PROFILE = os.environ.get("NOTARY_PROFILE") or "shenzhenpdf-notary"
STATUS = ROOT / "stack/apps/pdf/portable/friends/core-rs/crates/szfriends-helper/src/service/routes/status.rs"


def run(*args):
    return subprocess.check_output(args, stderr=subprocess.STDOUT, text=True).strip()


def match(pattern, text, label):
    result = re.search(pattern, text, re.MULTILINE)
    if not result:
        raise ValueError(f"could not read {label}")
    return result.groups()


def source_config():
    android = (ANDROID / "build.gradle.kts").read_text()
    android_build, = match(r"^\s*versionCode = (\d+)\s*$", android, "Android versionCode")
    android_version, = match(r'^\s*versionName = "([^"]+)"\s*$', android, "Android versionName")
    android_pin, = match(r'UPDATE_KEY", "\\"([A-Za-z0-9+/=]+)\\""\)', android, "Android update pin")
    mac = (MAC / "CMakeLists.txt").read_text()
    mac_build, = match(r"^set\(SZCHAT_BUILD (\d+)\)$", mac, "Mac build")
    mac_version, = match(r"^project\(SZChat VERSION ([\d.]+) ", mac, "Mac version")
    mac_pin, = match(r'key: Data\(base64Encoded: "([A-Za-z0-9+/=]+)"\)', (MAC / "MacUpdateFeed.swift").read_text(), "Mac update pin")
    hinted = match(r"^const SZCHAT_RELEASE: \[u32; 2\] = \[(\d+),\s*(\d+)\];", STATUS.read_text(), "Friends release hint")
    if any(int(hint) < int(build) for hint, build in zip(hinted, (android_build, mac_build))):
        # Friends then hear of the new build at their daily check only, not from a friend who has it.
        print(f"Note: SZCHAT_RELEASE is {', '.join(hinted)}, the apps are {android_build} and {mac_build}")
    if android_pin != mac_pin:
        raise ValueError("Android and Mac update key pins differ")
    return (int(android_build), android_version), (int(mac_build), mac_version), android_pin.encode("ascii")


def android_tools(sdk):
    directories = [
        path for path in (sdk / "build-tools").glob("*")
        if re.fullmatch(r"\d+\.\d+\.\d+", path.name)
        and all((path / tool).is_file() for tool in ("aapt2", "apksigner"))
    ]
    if not directories:
        raise ValueError(f"Android SDK build tools not found under {sdk}")
    return max(directories, key=lambda path: tuple(map(int, path.name.split("."))))


def apk_signers(apksigner, apk):
    details = run(apksigner, "verify", "--print-certs", apk)
    signers = re.findall(
        r"^(?:[A-Za-z0-9.]+ )?Signer(?: #\d+)?(?::)? certificate SHA-256 digest: ([0-9A-Fa-f]{64})$",
        details, re.MULTILINE,
    )
    if not signers:
        raise ValueError(f"no APK signing certificate found in {apk}")
    return {digest.lower() for digest in signers}


def library_size(apk):
    with ZipFile(apk) as archive:
        entries = [entry for entry in archive.infolist() if entry.filename.startswith("lib/")]
    if other := {entry.filename.split("/")[1] for entry in entries} - {"arm64-v8a"}:
        raise ValueError(f"{apk} has libraries for {', '.join(sorted(other))}, only arm64-v8a is released")
    return next((entry.file_size for entry in entries if entry.filename == LIBRARY), 0)


def check_library(apk, previous):
    # Gradle packages an APK without the library just as happily, and the app then opens
    # to an empty list. A library half the size of the last one is not the real one either.
    size, before = library_size(apk), library_size(previous)
    if not size:
        raise ValueError(f"Android APK is missing {LIBRARY}")
    if size < before / 2:
        raise ValueError(f"{LIBRARY} is only {size:,} bytes, the previous release has {before:,}")


def check_android(args, expected, pin):
    tools = android_tools(args.android_sdk)
    badging = run(tools / "aapt2", "dump", "badging", args.apk)
    package, build, version = match(
        r"^package: name='([^']+)' versionCode='(\d+)' versionName='([^']+)'", badging, "APK metadata"
    )
    if package != "app.shenzhen.messenger" or (int(build), version) != expected:
        raise ValueError(f"Android APK has {package} {version} ({build}), expected app.shenzhen.messenger {expected[1]} ({expected[0]})")
    if "native-code: 'arm64-v8a'" not in badging.splitlines():
        raise ValueError("Android APK must target ARM64")
    check_library(args.apk, args.previous_apk)
    signer = tools / "apksigner"
    if apk_signers(signer, args.apk) != apk_signers(signer, args.previous_apk):
        raise ValueError("Android APK signer differs from the previous release")
    with ZipFile(args.apk) as archive:
        if not any(pin in archive.read(name) for name in archive.namelist() if re.fullmatch(r"classes\d*\.dex", name)):
            raise ValueError("Android APK is missing the configured update key pin")
    print(f"Verified Android {version} build {build} and its signing identity")


def check_mac(args, expected, pin, temporary):
    contents = args.mac_app / "Contents"
    with (contents / "Info.plist").open("rb") as source:
        info = plistlib.load(source)
    build = int(info["CFBundleVersion"])
    version = info["CFBundleShortVersionString"]
    if info["CFBundleIdentifier"] != "app.shenzhen.szchat" or (build, version) != expected:
        raise ValueError(f"Mac bundle has {info['CFBundleIdentifier']} {version} ({build}), expected app.shenzhen.szchat {expected[1]} ({expected[0]})")
    binary = contents / "MacOS" / info["CFBundleExecutable"]
    helper = contents / "MacOS/szchat-helper"
    if any(run("lipo", "-archs", path) != "arm64" for path in (binary, helper)):
        raise ValueError("Mac app and helper must target Apple Silicon")
    print(run(sys.executable, "-B", MAC / "helper/verify-bundle.py", args.mac_build_dir, args.mac_app))
    previous = args.previous_mac
    if previous.is_file():
        extracted = temporary / "previous-mac"
        run("ditto", "-x", "-k", previous, extracted)
        previous = extracted / "SZ Chat.app"
    if not previous.is_dir():
        raise ValueError(f"previous Mac bundle is missing: {previous}")
    verifier = runpy.run_path(str(MAC / "helper/verify-bundle.py"))
    verifier["verify_signatures"](previous, previous / "Contents/MacOS/szchat-helper", "app.shenzhen.szchat")
    runpy.run_path(str(MAC / "deploy-mac.py"))["verify_update"](args.mac_app, [previous])
    with binary.open("rb") as stream, mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as executable:
        if executable.find(pin) < 0:
            raise ValueError("Mac executable is missing the configured update key pin")
    print(f"Verified Mac {version} build {build} and the app and helper signing identities")


def windows_release(installer):
    """The version and build that the Windows installer itself carries (desktop/SZChat/windows/setup.iss)."""
    data = installer.read_bytes()
    at = data.find(struct.pack("<II", 0xFEEF04BD, 0x10000))
    if data[:2] != b"MZ" or at < 0:
        raise ValueError(f"not a Windows installer: {installer}")
    high, low = struct.unpack_from("<II", data, at + 8)
    build = low & 0xFFFF
    if not build:
        raise ValueError(f"the Windows installer has no build number: {installer}")
    print(f"Windows installer {high >> 16}.{high & 0xFFFF}.{low >> 16} build {build}")
    return build, f"{high >> 16}.{high & 0xFFFF}.{low >> 16}"


def ask_tool(*args, limit):
    try:
        result = subprocess.run(["xcrun", "notarytool", *args, "--output-format", "json"], capture_output=True, text=True, timeout=limit)
        return json.loads(result.stdout)
    except subprocess.TimeoutExpired:
        raise ValueError("Apple's notary tool did not finish in time") from None
    except ValueError:
        raise ValueError(f"no answer from Apple's notary service: {(result.stderr or result.stdout).strip()}") from None


def ask_apple(app, temporary):
    """Send the app to Apple and wait for the answer. Returns the submission's number."""
    upload = temporary / "notarize.zip"
    run("ditto", "-c", "-k", "--keepParent", app, upload)
    print(f"Sending {upload.stat().st_size / 1e6:.0f} MB to Apple for notarization. This usually takes a few minutes.", flush=True)
    answer = apple_upload = None
    if all((ROOT / name).is_file() for name in ("apple_upload.py", "upload_line.py")):
        # Only on the Mac that publishes: another way for a line on which Apple's own tool breaks off.
        sys.path.insert(0, str(ROOT))
        import apple_upload
        import upload_line
        upload_line.end_together()
        try:
            answer = apple_upload.notarize(upload, f"SZChat-{hashlib.sha256(upload.read_bytes()).hexdigest()[:12]}.zip")
        except (apple_upload.NotSent, OSError, KeyError, subprocess.SubprocessError) as problem:
            print(f"The quick way to Apple did not work ({type(problem).__name__}: {problem}); now with Apple's tool.", flush=True)
    profile = ("--keychain-profile", NOTARY_PROFILE)
    if not answer:
        with upload_line.alone("the upload with Apple's tool") if apple_upload else contextlib.nullcontext():
            answer = ask_tool("submit", upload, *profile, limit=3600)
        if not answer.get("id"):
            raise ValueError(f"Apple's notary service took no file: {answer.get('message', answer)}")
        answer |= ask_tool("wait", answer["id"], *profile, "--timeout", "1h", limit=4000)
    if answer.get("status") != "Accepted":
        details = answer.get("details") or answer.get("message", "")
        if answer.get("id") and "details" not in answer:
            details = run("xcrun", "notarytool", "log", answer["id"], *profile)
        raise ValueError(f"Apple did not notarize the app ({answer.get('status', 'no status')}): {details}")
    return answer["id"]


def notarize(app, temporary):
    """Attach Apple's ticket, so that the app opens without a warning. Without one yet, Apple gets the app first."""
    if not subprocess.run(["xcrun", "stapler", "staple", app], capture_output=True).returncode:
        number = "of an earlier run"
    else:
        number = ask_apple(app, temporary)
        for turn in range(5):                             # the ticket can come a little after the answer
            time.sleep(10 * turn)
            if not subprocess.run(["xcrun", "stapler", "staple", app], capture_output=True).returncode:
                break
    run("xcrun", "stapler", "staple", app)
    run("xcrun", "stapler", "validate", app)
    run("codesign", "--verify", "--deep", "--strict", app)
    run("spctl", "--assess", "--type", "execute", app)
    print(f"Notarized the Mac app (submission {number})")


def stage_release(args, temporary, android, mac, pin):
    public_pem = temporary / "public.pem"
    public_pem.write_bytes(openssl("pkey", "-in", args.key, "-pubout"))
    check_public_key(public_pem)
    public_der = openssl("pkey", "-pubin", "-in", public_pem, "-outform", "DER")
    if base64.b64encode(public_der) != pin:
        raise ValueError("manifest signing key does not match the installed client pins")
    stage = temporary / "assets"
    # The same installer without packing, from the same build (windows/package.ps1).
    plain = args.windows and args.windows.with_name("SZChat-windows-x64-plain.exe")
    if plain and not together(args.windows, plain.name):
        print("No differences for windows-x64: the installer without packing is missing or from another build")
        plain = None
    releases = []
    if "android" in args.only:
        releases.append(("android-arm64", android, args.apk, args.android_notes))
    if "mac" in args.only:
        # The ticket becomes part of the app. The ZIP and its signed digest come after it.
        notarize(args.mac_app, temporary)
        zipped = temporary / "SZ Chat.zip"
        run("ditto", "-c", "-k", "--keepParent", args.mac_app, zipped)
        releases.append(("macos-arm64", mac, zipped, args.mac_notes))
    if args.windows:
        releases.append(("windows-x64", windows_release(args.windows), args.windows, args.windows_notes))
    for platform, (build, version), artifact, notes in releases:
        prepare(stage, args.key, public_pem, platform, build, version, artifact, notes,
                args.previous_assets if args.previous_assets and files(args.previous_assets, platform)[0].exists() else None,
                args.bases / platform if args.bases else None, plain if platform == "windows-x64" else None)
        verify(stage, public_pem, platform)
    count = len(list(stage.iterdir()))
    stage.rename(args.stage)
    print(f"Prepared {count} release assets in {args.stage}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sdk = os.environ.get("ANDROID_HOME") or os.environ.get("ANDROID_SDK_ROOT") or Path.home() / "Library/Android/sdk"
    parser.add_argument("--android-sdk", type=Path, default=Path(sdk))
    parser.add_argument("--apk", type=Path, default=ANDROID / "build/outputs/apk/preview/SZMessenger-preview.apk")
    parser.add_argument("--mac-app", type=Path, default=MAC_OUTPUT / "SZ Chat.app")
    parser.add_argument("--mac-build-dir", type=Path, default=MAC_OUTPUT)
    parser.add_argument("--previous-apk", type=Path, default=DIST / "SZChat-preview.apk")
    parser.add_argument("--previous-mac", type=Path, default=DIST / "SZChat-macOS-arm64.zip")
    parser.add_argument("--previous-assets", type=Path)
    parser.add_argument("--bases", type=Path, help="earlier packages, <platform>/<build>, to make differences from")
    parser.add_argument("--android-notes", default="")
    parser.add_argument("--mac-notes", default="")
    parser.add_argument("--only", choices=("android", "mac", "windows"), action="append",
                        help="release only this platform; the others keep their files")
    parser.add_argument("--windows", type=Path, help="the Windows installer, SZChat-windows-x64.exe")
    parser.add_argument("--windows-notes", default="")
    parser.add_argument("--check", action="store_true", help="check artifacts without preparing a release")
    parser.add_argument("--key", type=Path, help="offline P-256 release private PEM")
    parser.add_argument("--stage", type=Path, help="a new directory for the verified assets")
    args = parser.parse_args()
    args.only = args.only or ["android", "mac"]
    if args.check and (args.stage or args.key):
        parser.error("--check uses neither --stage nor --key")
    if not args.check and (not args.key or not args.stage or os.path.lexists(args.stage)):
        parser.error("preparation requires --key and a new --stage directory")
    try:
        android, mac, pin = source_config()
        with tempfile.TemporaryDirectory(prefix=".szchat-release-", dir=args.stage.parent if args.stage else None) as temporary:
            temporary = Path(temporary)
            if not args.check:
                # Package the same copies that passed the signing and version checks.
                if "android" in args.only:
                    args.apk = Path(shutil.copyfile(args.apk, temporary / "SZMessenger-preview.apk"))
                if "mac" in args.only:
                    app = temporary / "SZ Chat.app"
                    run("ditto", args.mac_app, app)
                    args.mac_app = app
            if "android" in args.only:
                check_android(args, android, pin)
            if "mac" in args.only:
                check_mac(args, mac, pin, temporary)
            if not args.check:
                stage_release(args, temporary, android, mac, pin)
    except subprocess.CalledProcessError as exc:
        parser.exit(1, f"prepare release: {exc.output or exc}\n")
    except (OSError, ValueError, KeyError, BadZipFile) as exc:
        parser.exit(1, f"prepare release: {exc}\n")


if __name__ == "__main__":
    main()
