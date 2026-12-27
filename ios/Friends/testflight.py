#!/usr/bin/env python3
"""Build SZ Chat for TestFlight, check the package and, only with --upload, send it to App Store Connect."""
import argparse
import base64
import datetime
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
import zipfile

from adhoc import Refused, identities, now, output, read_profile, require, stage
from configure import GROUP, GROUPS, generate
from device import APP, EXT, ROOT

TEAM = "66LJ4BV7Q3"
OUT = ROOT / "DerivedData" / "TestFlight"
# The gentle way to Apple through our own server exists only on the Mac that publishes. A copy of this folder uses it too.
TOOLS = next((f for f in (ROOT.parents[1], Path.home() / "Projects/sz-messenger") if all((f / n).is_file() for n in ("apple_upload.py", "upload_line.py"))), None)
if TOOLS:
    sys.path.insert(0, str(TOOLS))
    import upload_line
# Both files stay outside the project: Apple's own tools look for keys in this folder.
KEYS = Path.home() / ".appstoreconnect" / "private_keys"
SETTINGS = Path.home() / ".appstoreconnect" / "szchat.json"
PROFILES = Path.home() / "Library/Developer/Xcode/UserData/Provisioning Profiles"
HOTSPOT = "com.apple.developer.networking.HotspotConfiguration"
LIMIT = ["nice", "-n", "10"]

# Apple's required-reason APIs, as the symbols an arm64 iOS binary imports.
REASONS = {
    "NSPrivacyAccessedAPICategoryFileTimestamp": {
        "_stat", "_fstat", "_fstatat", "_lstat", "_getattrlist", "_getattrlistbulk", "_fgetattrlist", "_getattrlistat",
        "_NSFileCreationDate", "_NSFileModificationDate", "_NSURLContentModificationDateKey", "_NSURLCreationDateKey"},
    "NSPrivacyAccessedAPICategoryDiskSpace": {
        "_statfs", "_statvfs", "_fstatfs", "_fstatvfs", "_NSFileSystemFreeSize", "_NSFileSystemSize",
        "_NSURLVolumeAvailableCapacityKey", "_NSURLVolumeAvailableCapacityForImportantUsageKey",
        "_NSURLVolumeAvailableCapacityForOpportunisticUsageKey", "_NSURLVolumeTotalCapacityKey"},
    "NSPrivacyAccessedAPICategorySystemBootTime": {"_mach_absolute_time"},
    "NSPrivacyAccessedAPICategoryUserDefaults": {"_OBJC_CLASS_$_NSUserDefaults"},
}
SELECTORS = {"NSPrivacyAccessedAPICategorySystemBootTime": b"systemUptime",
             "NSPrivacyAccessedAPICategoryActiveKeyboards": b"activeInputModes"}
# Mac-only calls that exist in iOS's libraries without being public there. Apple refuses builds that import them.
MAC_ONLY = re.compile(r"_(SCDynamicStore|SCPreferences|SCNetworkSet|SCNetworkService|SCNetworkInterface|SCNetworkProtocol)")


def private(path):
    info = path.lstat()
    require(path.is_file() and not path.is_symlink() and info.st_uid == os.getuid() and not info.st_mode & 0o077,
            f"{path} must be a file only you can read. Run: chmod 600 '{path}'")


def setup(key, issuer):
    found = re.fullmatch(r"AuthKey_([A-Z0-9]{10})\.p8", key.name)
    require(found, "Pass the App Store Connect key under its original name, AuthKey_XXXXXXXXXX.p8.")
    require(re.fullmatch(r"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}", issuer), "The Issuer ID looks like 8-4-4-4-12 characters.")
    KEYS.mkdir(parents=True, exist_ok=True, mode=0o700)
    target = KEYS / key.name
    if key.resolve() != target.resolve():
        require(not target.exists(), f"{target} already exists.")
        shutil.copyfile(key, target)
    target.chmod(0o600)
    saved = json.loads(SETTINGS.read_text()) if SETTINGS.exists() else {}
    saved.update(key_id=found[1], issuer_id=issuer)
    SETTINGS.write_text(json.dumps(saved, indent=1) + "\n")
    SETTINGS.chmod(0o600)
    print("Saved. The key is in", target, "and the project holds no copy.")


def settings():
    require(SETTINGS.exists(), "No App Store Connect key yet. Run once: python3 -B testflight.py "
            "--setup /path/to/AuthKey_XXXXXXXXXX.p8 --issuer ISSUER_ID")
    private(SETTINGS)
    saved = json.loads(SETTINGS.read_text())
    saved["key"] = KEYS / f"AuthKey_{saved['key_id']}.p8"
    require(saved["key"].exists(), f"The key file {saved['key']} is missing.")
    private(saved["key"])
    return saved


class Apple:
    """The few App Store Connect calls needed. Only create_profile and send change something."""

    def __init__(self, saved):
        self.saved = saved

    def token(self):
        def text(raw):
            return base64.urlsafe_b64encode(raw).rstrip(b"=")
        start = int(time.time())
        head = {"alg": "ES256", "kid": self.saved["key_id"], "typ": "JWT"}
        claims = {"iss": self.saved["issuer_id"], "iat": start, "exp": start + 600, "aud": "appstoreconnect-v1"}
        body = text(json.dumps(head).encode()) + b"." + text(json.dumps(claims).encode())
        der = subprocess.run(["openssl", "dgst", "-sha256", "-sign", str(self.saved["key"])], input=body,
                             stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, check=True).stdout
        # ECDSA gives SEQUENCE(INTEGER r, INTEGER s); a token carries r and s as 32 bytes each.
        r = der[4:4 + der[3]]
        s = der[6 + der[3]:]
        return (body + b"." + text(b"".join(int.from_bytes(n, "big").to_bytes(32, "big") for n in (r, s)))).decode()

    def call(self, path, body=None, method=None, **query):
        url = "https://api.appstoreconnect.apple.com/v1/" + path
        if query:
            url += "?" + urllib.parse.urlencode({k.replace("__", "[") + ("]" if "__" in k else ""): v
                                                 for k, v in query.items()})
        for attempt in range(4):
            request = urllib.request.Request(url, method=method, headers={"Authorization": "Bearer " + self.token()})
            if body:
                request.data = json.dumps(body).encode()
                request.add_header("Content-Type", "application/json")
            try:
                with urllib.request.urlopen(request, timeout=30) as answer:
                    return json.load(answer)
            except urllib.error.HTTPError as error:
                if error.code < 500 and error.code != 429:
                    try:
                        detail = "; ".join(e.get("detail") or e.get("title", "") for e in json.load(error)["errors"])
                    except (ValueError, KeyError):
                        detail = ""
                    hint = {401: " Check the Key ID and the Issuer ID, and that the key was not revoked.",
                            403: " The key's role is too low (App Manager or Admin is needed), or an Apple agreement "
                                 "waits for the Account Holder."}.get(error.code, "")
                    raise Refused(f"Apple refused ({error.code}): {detail}{hint}") from None
                problem = f"HTTP {error.code}"
            except OSError as error:
                problem = str(error)
            if body or attempt == 3:
                break
            time.sleep(5 * (attempt + 1))
        raise Refused(f"App Store Connect did not answer ({problem}). Run the same command again.")

    def app(self):
        found = [a for a in self.call("apps", filter__bundleId=APP)["data"] if a["attributes"]["bundleId"] == APP]
        require(found, f"App Store Connect has no app for {APP} yet: Apps → + → New App.")
        return found[0]["id"]

    def bundle(self, identifier):
        found = [b for b in self.call("bundleIds", filter__identifier=identifier, limit=200)["data"]
                 if b["attributes"]["identifier"] == identifier]
        return found[0]["id"] if found else None

    def capabilities(self, bundle):
        return {c["attributes"]["capabilityType"] for c in self.call(f"bundleIds/{bundle}/bundleIdCapabilities")["data"]}

    def builds(self, app):
        return self.call("builds", filter__app=app, sort="-uploadedDate", limit=200)["data"]

    def send(self, package, version, number):
        """Apple's build uploads: reserve, deliver in the parts Apple asks for, commit, and wait for the first check."""
        import apple_upload

        def ask(*args, **more):
            for turn in range(5):
                try:
                    return self.call(*args, **more)["data"]
                except Refused as problem:
                    if "did not answer" not in str(problem) or turn == 4:
                        raise
                    time.sleep(5 * (turn + 1))

        upload = ask("buildUploads", {"data": {
            "type": "buildUploads", "attributes": {"cfBundleShortVersionString": version, "cfBundleVersion": str(number), "platform": "IOS"},
            "relationships": {"app": {"data": {"type": "apps", "id": self.app()}}}}})
        size = package.stat().st_size
        file = ask("buildUploadFiles", {"data": {
            "type": "buildUploadFiles", "attributes": {"assetType": "ASSET", "fileName": package.name, "fileSize": size, "uti": "com.apple.ipa"},
            "relationships": {"buildUpload": {"data": {"type": "buildUploads", "id": upload["id"]}}}}})
        for turn in range(12):
            parts = file["attributes"].get("uploadOperations") or []
            if sum(p["length"] for p in parts) == size:
                break
            time.sleep(5)
            file = ask("buildUploadFiles/" + file["id"])
        else:
            raise Refused("Apple gave no complete list of addresses for the upload.")
        print(f"Sending {size / 1e6:.0f} MB to App Store Connect in {len(parts)} parts…", flush=True)
        try:
            apple_upload.deliver(package, [{
                "method": p["method"], "url": p["url"], "offset": p["offset"], "length": p["length"],
                "headers": [(h["name"], h["value"]) for h in p.get("requestHeaders") or []]} for p in parts])
        except apple_upload.NotSent as problem:
            raise Refused(f"The upload failed: {problem}. Send the same package again with --send.") from None
        ask("buildUploadFiles/" + file["id"], {"data": {"type": "buildUploadFiles", "id": file["id"], "attributes": {"uploaded": True}}},
            method="PATCH")
        print("Apple has the package and checks it…", flush=True)
        for turn in range(120):
            time.sleep(15)
            try:
                state = self.call("buildUploads/" + upload["id"])["data"]["attributes"]["state"]
            except Refused as problem:
                print(problem, flush=True)
                continue
            if state["state"] == "FAILED":
                raise Refused("Apple refused the build:\n  " + "\n  ".join(e.get("description", "") for e in state["errors"]))
            if state["state"] == "COMPLETE":
                return
        print("Apple is still checking it; look again later with --status.")

    def create_profile(self, identifier, bundle, valid):
        certificate = next((c["id"] for c in self.call("certificates", limit=200)["data"]
                            if fingerprint(base64.b64decode(c["attributes"]["certificateContent"])) in valid), None)
        require(certificate, "Apple's list has no certificate matching the Apple Distribution one in this Mac's keychain.")
        name = f"SZ Chat TestFlight {identifier.rpartition('.')[2]} {datetime.datetime.now():%Y-%m-%d %H%M%S}"
        made = self.call("profiles", {"data": {
            "type": "profiles", "attributes": {"name": name, "profileType": "IOS_APP_STORE"},
            "relationships": {"bundleId": {"data": {"type": "bundleIds", "id": bundle}},
                              "certificates": {"data": [{"type": "certificates", "id": certificate}]}}}})["data"]["attributes"]
        PROFILES.mkdir(parents=True, exist_ok=True)
        (PROFILES / (made["uuid"] + ".mobileprovision")).write_bytes(base64.b64decode(made["profileContent"]))
        print("Created the App Store profile", name)


def fingerprint(certificate):
    return hashlib.sha1(certificate).hexdigest().upper()


def signers():
    found = identities(output("security", "find-identity", "-v", "-p", "codesigning").decode())
    valid = {key for key, team in found.items() if team == TEAM}
    require(valid, "No valid Apple Distribution certificate of this team in the login keychain.")
    return valid


def store_profile(identifier, valid, needed):
    """The newest installed App Store profile for this ID that carries every needed entitlement."""
    found = []
    for path in PROFILES.glob("*.mobileprovision"):
        try:
            profile = read_profile(path)
            ent = profile["Entitlements"]
            usable = {fingerprint(c) for c in profile["DeveloperCertificates"]} & valid
            if (ent["application-identifier"].partition(".")[2] == identifier and TEAM in profile["TeamIdentifier"]
                    and "ProvisionedDevices" not in profile and not profile.get("ProvisionsAllDevices")
                    and not profile.get("IsXcodeManaged") and ent.get("get-task-allow") is False
                    and ent.get("beta-reports-active") is True and profile["ExpirationDate"] > now() and usable
                    and all(value in ent.get(key, []) if key == GROUPS else ent.get(key) == value
                            for key, value in needed.items())):
                found.append(dict(profile, identities=usable))
        except (OSError, KeyError, ValueError, subprocess.CalledProcessError, plistlib.InvalidFileException):
            continue
    return max(found, key=lambda p: p["CreationDate"], default=None)


def entitlements(broadcast):
    return {"aps-environment": "production", HOTSPOT: True, **({GROUPS: GROUP} if broadcast else {})}


def prerequisites(apple, broadcast):
    """What Apple's side has. Reads only."""
    app = apple.app()
    wanted = {APP: {"PUSH_NOTIFICATIONS": "Push Notifications", "HOT_SPOT": "Hotspot Configuration"}}
    if broadcast:
        wanted[APP]["APP_GROUPS"] = "App Groups"
        wanted[EXT] = {"APP_GROUPS": "App Groups"}
    bundles, missing = {}, []
    for identifier, needed in wanted.items():
        bundles[identifier] = apple.bundle(identifier)
        if not bundles[identifier]:
            missing.append(f"App ID {identifier} is not registered")
            continue
        has = apple.capabilities(bundles[identifier])
        missing += [f"{label} is not ticked on {identifier}" for key, label in needed.items() if key not in has]
    require(not missing, "Still to do in Certificates, Identifiers & Profiles:\n  " + "\n  ".join(missing))
    numbers = [int(b["attributes"]["version"]) for b in apple.builds(app) if b["attributes"]["version"].isdecimal()]
    return bundles, max(numbers, default=0)


def profiles(apple, bundles, valid, broadcast):
    result = []
    for identifier in (APP, EXT) if broadcast else (APP,):
        needed = entitlements(broadcast) if identifier == APP else {GROUPS: GROUP}
        profile = store_profile(identifier, valid, needed)
        if not profile:
            apple.create_profile(identifier, bundles[identifier], valid)
            profile = store_profile(identifier, valid, needed)
        require(profile, f"The new profile for {identifier} lacks something: open App Groups on that App ID, "
                f"press Configure and select {GROUP}.")
        result.append(profile)
    return result if broadcast else result + [None]


def project_number():
    return int(re.search(r'CURRENT_PROJECT_VERSION: "(\d+)"', (ROOT / "project.yml").read_text())[1])


def archive(work, broadcast, number, saved, app_profile=None, extension_profile=None):
    toolchain = Path(output("rustup", "which", "rustc").decode().strip()).parent
    env = dict(os.environ, PATH=str(toolchain) + os.pathsep + os.environ["PATH"],
               IPHONEOS_DEPLOYMENT_TARGET="17.0", CARGO_TARGET_DIR=str(ROOT / "Bridge/target"))
    print("Building the Friends service…", flush=True)
    subprocess.run([*LIMIT, "cargo", "build", "--quiet", "-j", "4", "--locked", "--release", "--target", "aarch64-apple-ios",
                    "--config", "../../../stack/apps/pdf/portable/friends/core-rs/phone.toml"],
                   cwd=ROOT / "Bridge", env=env, check=True)
    subprocess.run([sys.executable, "-B", "prepare.py"], cwd=work, check=True)
    generate(broadcast, "production", app_profile, extension_profile, root=work)
    path = work / "DerivedData/CallCapabilities.entitlements"
    path.write_bytes(plistlib.dumps(dict(plistlib.loads(path.read_bytes()), **{HOTSPOT: True})))
    path = work / "Generated/Info.plist"
    info = plistlib.loads(path.read_bytes())
    # Export compliance is the owner's legal statement: absent until they record it, then App Store Connect asks per build.
    if isinstance(saved.get("uses_non_exempt_encryption"), bool):
        info["ITSAppUsesNonExemptEncryption"] = saved["uses_non_exempt_encryption"]
        if saved.get("encryption_code"):
            info["ITSEncryptionExportComplianceCode"] = saved["encryption_code"]
    if saved.get("public_invitation"):
        info["SZTestFlightCode"] = saved["public_invitation"]
    path.write_bytes(plistlib.dumps(info))
    print("Building the app…", flush=True)
    target = work / "SZChat.xcarchive"
    log = OUT / "build.log"
    with log.open("wb") as written:
        done = subprocess.run([*LIMIT, "xcodebuild", "-project", "SZMessenger.xcodeproj", "-scheme", "SZMessenger",
                               "-configuration", "Release", "-derivedDataPath", str(work / "DerivedData"),
                               "-destination", "generic/platform=iOS", "-archivePath", str(target), "-jobs", "4",
                               "ARCHS=arm64", "RUST_PROFILE=release", f"CURRENT_PROJECT_VERSION={number}",
                               "DEVELOPMENT_TEAM=" + TEAM, *([] if app_profile else ["CODE_SIGNING_ALLOWED=NO"]), "archive"],
                              cwd=work, stdout=written, stderr=subprocess.STDOUT)
    if done.returncode:
        lines = dict.fromkeys(l for l in log.read_text(errors="replace").splitlines() if "error:" in l)
        raise Refused(f"The build failed. The full log is {log}\n" + "\n".join(list(lines)[:8]))
    return target


def check_binary(bundle, info, errors):
    binary = bundle / info["CFBundleExecutable"]
    if output("lipo", "-archs", str(binary)).split() != [b"arm64"]:
        errors.append(f"{bundle.name}: not a plain arm64 device binary")
    for line in output("otool", "-L", str(binary)).decode().splitlines()[1:]:
        library = line.split()[0]
        if not library.startswith(("/System/Library/Frameworks/", "/usr/lib/")):
            errors.append(f"{bundle.name}: links {library}, which is not a public iOS library")
    imports = {line.split()[-1] for line in output("nm", "-u", str(binary)).decode().splitlines() if line.strip()}
    mac = sorted(s for s in imports if MAC_ONLY.match(s))
    if mac:
        errors.append(f"{bundle.name}: imports calls that are not public on iOS: {', '.join(mac)}")
    raw = binary.read_bytes()
    used = {name for name, symbols in REASONS.items() if symbols & imports}
    used |= {name for name, selector in SELECTORS.items() if b"\0" + selector + b"\0" in raw}
    manifest = bundle / "PrivacyInfo.xcprivacy"
    declared = {}
    if manifest.is_file():
        declared = {row["NSPrivacyAccessedAPIType"]: row["NSPrivacyAccessedAPITypeReasons"]
                    for row in plistlib.loads(manifest.read_bytes())["NSPrivacyAccessedAPITypes"]}
    for name in sorted(used - {k for k, v in declared.items() if v}):
        errors.append(f"{bundle.name}: PrivacyInfo.xcprivacy gives no reason for {name}")


def check_app(app, broadcast, number, signed):
    """What App Store Connect refuses on upload, as far as it can be seen here."""
    errors = []
    info = plistlib.loads((app / "Info.plist").read_bytes())
    plugin = app / "PlugIns" / "ScreenBroadcast.appex"
    bundles = [(app, info, APP)]
    if broadcast:
        bundles.append((plugin, plistlib.loads((plugin / "Info.plist").read_bytes()), EXT))
        if bundles[1][1]["NSExtension"].get("RPBroadcastProcessMode") != "RPBroadcastProcessModeSampleBuffer":
            errors.append("ScreenBroadcast.appex: RPBroadcastProcessMode belongs directly under NSExtension")
    elif (app / "PlugIns").exists():
        errors.append("contains an extension that was not asked for")
    for bundle, plist, identifier in bundles:
        if (plist["CFBundleIdentifier"], plist["CFBundleVersion"]) != (identifier, str(number)):
            errors.append(f"{bundle.name}: unexpected identifier or build number")
        if plist["CFBundleShortVersionString"] != info["CFBundleShortVersionString"]:
            errors.append(f"{bundle.name}: version differs from the app's")
        if plist.get("CFBundleSupportedPlatforms") != ["iPhoneOS"] or int(plist["DTPlatformVersion"].split(".")[0]) < 26:
            errors.append(f"{bundle.name}: not built with the iOS 26 SDK or later")
        check_binary(bundle, plist, errors)
    for key in ("NSCameraUsageDescription", "NSMicrophoneUsageDescription", "NSLocalNetworkUsageDescription",
                "NSBluetoothAlwaysUsageDescription"):
        if len(info.get(key, "")) < 20:
            errors.append(f"missing {key}")
    icons = info.get("CFBundleIcons", {}).get("CFBundlePrimaryIcon", {})
    if not icons.get("CFBundleIconName") or not (app / "Assets.car").is_file() or not list(app.glob("AppIcon60x60@2x*.png")):
        errors.append("the app icon is missing")
    if "UILaunchScreen" not in info:
        errors.append("the launch screen is missing")
    if len(info.get("UISupportedInterfaceOrientations~ipad", [])) != 4:
        errors.append("iPad needs all four orientations")
    if set(info["UIBackgroundModes"]) != {"audio", "voip", "remote-notification"}:
        errors.append("unexpected background modes")
    if info.get("SZPushEnvironment") != "production" or "SZAdHocAccess" in info or \
            "BGTaskSchedulerPermittedIdentifiers" in info:
        errors.append("this is not the TestFlight configuration")
    if not (app / "friends-id-words-v1.txt").is_file():
        errors.append("the Friends ID word list is missing")
    thanks = app / "ACKNOWLEDGEMENTS.txt"
    if not thanks.is_file() or "pinyin-data" not in thanks.read_text():
        errors.append("the acknowledgements are missing or older than the library")
    stray = [p.name for p in app.rglob("*") if p.name in (".DS_Store", "__MACOSX") or p.suffix in (".dylib", ".a", ".framework")]
    if stray:
        errors.append("files that do not belong in the app: " + ", ".join(sorted(set(stray))))
    if signed:
        output("codesign", "--verify", "--deep", "--strict", str(app))
        for bundle, _, identifier in bundles:
            ent = plistlib.loads(output("codesign", "-d", "--entitlements", "-", "--xml", str(bundle)))
            if (ent["application-identifier"].partition(".")[2] != identifier or ent.get("get-task-allow")
                    or ent.get("beta-reports-active") is not True
                    or (identifier == APP and (ent.get("aps-environment") != "production" or ent.get(HOTSPOT) is not True))
                    or (broadcast and ent.get(GROUPS) != [GROUP])):
                errors.append(f"{bundle.name}: unexpected signed entitlements")
    require(not errors, "App Store Connect would refuse this build:\n  " + "\n  ".join(errors))
    declared = info.get("ITSAppUsesNonExemptEncryption")
    print("Encryption question:", "asked on App Store Connect for this build" if declared is None else f"declared {declared}")
    return info


def export(work, made, app_profile, extension_profile):
    ids = {APP: app_profile["UUID"]}
    signer = app_profile["identities"]
    if extension_profile:
        ids[EXT] = extension_profile["UUID"]
        signer = signer & extension_profile["identities"]
    options = work / "export.plist"
    options.write_bytes(plistlib.dumps({
        "method": "app-store-connect", "destination": "export", "signingStyle": "manual", "teamID": TEAM,
        "signingCertificate": sorted(signer)[0], "provisioningProfiles": ids,
        "manageAppVersionAndBuildNumber": False, "uploadSymbols": True}))
    with (OUT / "export.log").open("wb") as written:
        done = subprocess.run(["xcodebuild", "-exportArchive", "-archivePath", str(made), "-exportPath", str(work / "export"),
                               "-exportOptionsPlist", str(options)], cwd=work, stdout=written, stderr=subprocess.STDOUT)
    require(done.returncode == 0, f"Packaging failed. Errors are in {OUT / 'export.log'}")
    package, = (work / "export").glob("*.ipa")
    return package


def altool(saved, action, package):
    """True, False for Apple's no, or None when only the line failed."""
    # The key is named by its ID; altool reads the file itself.
    command = ["xcrun", "altool", action, str(package), "--api-key", saved["key_id"],
               "--api-issuer", saved["issuer_id"], "--p8-file-path", str(saved["key"])]
    try:
        if TOOLS:
            with upload_line.alone("the check by Apple's tool"):
                done = upload_line.limited(command, 90)
        else:
            done = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    except subprocess.TimeoutExpired:
        print("Apple's tool took too long.", flush=True)
        return None
    if done.returncode == 0:
        return True
    told = done.stdout.decode(errors="replace")
    if "NSURLErrorDomain" in told or "network connection" in told:
        print("The connection to Apple broke off.", flush=True)
        return None
    print("\n".join(l[:600] for l in told.splitlines() if "X-Amz-" not in l), flush=True)   # those addresses let anyone upload
    return False


def send(saved, apple, package, version, number):
    """With Apple's tool, or through our own server when the line is too bad for it. That way exists only on the Mac that publishes."""
    valid = altool(saved, "--validate-app", package)
    require(valid is not False, "Apple's validation found problems (listed above). Nothing was uploaded.")
    require(valid or TOOLS, "Apple could not be reached. Nothing was uploaded. Run the same command again.")
    if TOOLS:
        apple.send(package, version, number)            # Apple checks the package there too
    else:
        sent = altool(saved, "--upload-package", package)
        require(sent is not False, "Apple refused the upload (see above).")
        require(sent, "The upload failed. Send the same package again with --send.")
    print(f"Uploaded build {number}. Apple processes it first; follow it with: python3 -B testflight.py --status")


def build(args, saved, apple=None):
    broadcast = args.broadcast == "on"
    valid = signers()
    app_profile = extension_profile = None
    uploaded = 0
    if apple:
        bundles, uploaded = prerequisites(apple, broadcast)
        app_profile, extension_profile = profiles(apple, bundles, valid, broadcast)
    number = args.build or max(project_number(), uploaded + 1)
    require(number > uploaded, f"Build {uploaded} is already on App Store Connect. Use a higher number.")
    OUT.mkdir(parents=True, exist_ok=True, mode=0o700)
    require(shutil.disk_usage(OUT).free > 4 << 30, "Less than 4 GB free on this Mac.")
    with tempfile.TemporaryDirectory(dir=OUT) as tmp:
        work = stage(Path(tmp))
        made = archive(work, broadcast, number, saved, app_profile, extension_profile)
        app = made / "Products/Applications/SZMessenger.app"
        info = check_app(app, broadcast, number, bool(apple))
        if not apple:
            keep(made, OUT / "SZChat-unsigned.xcarchive")
            print(f"Version {info['CFBundleShortVersionString']} ({number}) passes the local checks. It is unsigned and "
                  "was not sent:", OUT / "SZChat-unsigned.xcarchive")
            return
        package = export(work, made, app_profile, extension_profile)
        with zipfile.ZipFile(package) as packed:
            require(packed.testzip() is None, "The package is damaged.")
        opened = work / "opened"
        output("ditto", "-x", "-k", str(package), str(opened))
        check_app(opened / "Payload/SZMessenger.app", broadcast, number, True)
        final = OUT / "SZChat-testflight.ipa"
        package.replace(final)
        keep(made, OUT / "SZChat.xcarchive")
    print(f"Signed version {info['CFBundleShortVersionString']} ({number}):", final)
    if not args.upload:
        valid = altool(saved, "--validate-app", final)
        require(valid is not False, "Apple's validation found problems (listed above). Nothing was uploaded.")
        if not valid and TOOLS:
            print(f"Not checked by Apple yet, that happens when it is sent: --send '{final}'.")
            return
        require(valid, f"Apple could not be reached to validate it. Nothing was uploaded; send it with --send '{final}'.")
        print("Apple's validation passed. Nothing was uploaded; add --upload to send it.")
        return
    send(saved, apple, final, info["CFBundleShortVersionString"], number)


def send_again(saved, apple, package):
    """A package that this script signed and checked earlier."""
    with zipfile.ZipFile(package) as packed:
        info = plistlib.loads(packed.read("Payload/SZMessenger.app/Info.plist"))
    number = int(info["CFBundleVersion"])
    require(info["CFBundleIdentifier"] == APP and "SZAdHocAccess" not in info, f"{package} is not a TestFlight package of this app.")
    uploaded = max((int(b["attributes"]["version"]) for b in apple.builds(apple.app()) if b["attributes"]["version"].isdecimal()), default=0)
    require(number > uploaded, f"Build {uploaded} is already on App Store Connect.")
    send(saved, apple, package, info["CFBundleShortVersionString"], number)


def keep(source, target):
    if target.exists():
        shutil.rmtree(target)
    shutil.move(source, target)


def status(apple):
    app = apple.app()
    for row in apple.builds(app)[:5]:
        a = row["attributes"]
        beta = apple.call(f"builds/{row['id']}/buildBetaDetail")["data"]["attributes"]
        print(f"Build {a['version']}: {a['processingState'].lower()}, internal testers: "
              f"{beta['internalBuildState'].replace('_', ' ').lower()}, external testers: "
              f"{beta['externalBuildState'].replace('_', ' ').lower()}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    what = parser.add_mutually_exclusive_group()
    what.add_argument("--upload", action="store_true", help="build, sign, validate and send to App Store Connect")
    what.add_argument("--send", type=Path, metavar="IPA", help="send a package that was built and signed here before")
    what.add_argument("--check", action="store_true", help="only check that everything on Apple's side exists")
    what.add_argument("--local", action="store_true", help="unsigned build and local checks, without contacting Apple")
    what.add_argument("--status", action="store_true", help="show the latest builds on TestFlight")
    what.add_argument("--setup", type=Path, metavar="AuthKey_ID.p8", help="store the App Store Connect key outside the project")
    parser.add_argument("--issuer", help="Issuer ID shown above the keys, with --setup")
    parser.add_argument("--build", type=int, help="use this build number instead of the next free one")
    parser.add_argument("--broadcast", choices=["on", "off"], default="on", help="include whole-screen sharing")
    args = parser.parse_args()
    if TOOLS:
        upload_line.end_together()
    if args.setup:
        require(args.issuer, "Add --issuer ISSUER_ID.")
        return setup(args.setup, args.issuer)
    if args.local:
        return build(args, json.loads(SETTINGS.read_text()) if SETTINGS.exists() else {})
    saved = settings()
    apple = Apple(saved)
    if args.status:
        return status(apple)
    if args.send:
        return send_again(saved, apple, args.send)
    if args.check:
        signers()
        _, uploaded = prerequisites(apple, args.broadcast == "on")
        print("Everything is in place. Next build number:", args.build or max(project_number(), uploaded + 1))
        return
    build(args, saved, apple)


if __name__ == "__main__":
    os.umask(0o077)
    try:
        main()
    except Refused as error:
        sys.exit(str(error))
    except subprocess.CalledProcessError as error:
        sys.exit("Stopped: " + Path(next(a for a in error.cmd if a not in LIMIT)).name + " failed.")
