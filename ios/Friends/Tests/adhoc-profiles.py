"""Synthetic profiles and temporary projects. Optional unsigned builds never use a signing identity."""
import datetime
import hashlib
import json
import os
import secrets
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile
import unittest
import uuid
import zipfile
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import adhoc as a
from configure import generate

TEAM = "ABCDEFG123"
CERT = b"synthetic cert"
KEY = hashlib.sha1(CERT).hexdigest().upper()
VALID = {KEY: TEAM}
ACCESS = "ab" * 32


def profile(bundle=a.APP, *, push=False, group=False, **changes):
    ent = {"application-identifier": TEAM + "." + bundle,
           "com.apple.developer.team-identifier": TEAM, "get-task-allow": False}
    if push:
        ent["aps-environment"] = "production"
    if group:
        ent[a.GROUPS] = [a.GROUP]
    values = {"UUID": str(uuid.uuid4()), "CreationDate": a.now() - datetime.timedelta(days=1),
              "ExpirationDate": a.now() + datetime.timedelta(days=30), "DeveloperCertificates": [CERT],
              "ProvisionedDevices": ["synthetic"], "Entitlements": ent, "Platform": ["iOS"],
              "TeamIdentifier": [TEAM], "ApplicationIdentifierPrefix": [TEAM]}
    values.update(changes)
    return values


def candidate(*args, **kwargs):
    return a.eligible(profile(*args, **kwargs), VALID)


class AdHocTests(unittest.TestCase):
    def test_signing_identity_match(self):
        base = f'  1) {KEY} "Apple Distribution: Test Company ({TEAM})"'
        self.assertEqual(a.identities(base + "\n  1 valid identities found"), VALID)
        for bad in ("Apple Development", "iPhone Developer", "Developer ID Application"):
            self.assertEqual(a.identities(base.replace("Apple Distribution", bad)), {})
        for invalid in (base + " (CSSMERR_TP_CERT_EXPIRED)", base.replace(KEY, "invalid")):
            self.assertEqual(a.identities(invalid), {})
        self.assertIsNone(a.eligible(profile(), {KEY: "OTHER00000"}))

    def test_reject_other_distribution_types(self):
        for invalid in (dict(ProvisionsAllDevices=True), dict(IsXcodeManaged=True),
                        dict(ExpirationDate=a.now()), dict(CreationDate=a.now() + datetime.timedelta(days=1)),
                        dict(ProvisionedDevices=[]), dict(ProvisionedDevices=None),
                        dict(DeveloperCertificates=[b"unknown"]), dict(Platform=["tvOS"]),
                        dict(TeamIdentifier=["wrong"]), dict(ApplicationIdentifierPrefix=["OTHER00000"])):
            with self.subTest(field=list(invalid)):
                self.assertIsNone(candidate(**invalid))
        for key, value in (("get-task-allow", True), ("get-task-allow", 0),
                           ("beta-reports-active", True), ("aps-environment", "development")):
            p = profile()
            p["Entitlements"][key] = value
            self.assertIsNone(a.eligible(p, VALID))
        p = profile()
        del p["Entitlements"]["get-task-allow"]
        self.assertIsNone(a.eligible(p, VALID))

    def test_distribution_selection(self):
        exact = candidate(push=True, group=True)
        ext = candidate(a.EXT, group=True)
        for pattern in ("*", "app.shenzhen.*"):
            wildcard = candidate(pattern)
            with self.assertRaises(a.Refused):
                a.select_profiles([wildcard])
            self.assertEqual(a.select_profiles([wildcard, ext, exact]), (exact, ext, "production"))
            for mode in ("broadcast", "push"):
                with self.assertRaises(a.Refused):
                    a.select_profiles([wildcard, ext], **{mode:"on"})
        for pattern in ("app.shenzhen.foo", "app.shenzhen.mess*", "app.*.messenger", "org.other.*"):
            with self.assertRaises(a.Refused):
                a.select_profiles([candidate(pattern)])
        self.assertEqual(a.select_profiles([exact, ext], "off", "off"), (exact, None, None))
        for mismatch in (candidate(a.EXT), dict(ext, TeamIdentifier=["OTHER00000"]),
                         dict(ext, ApplicationIdentifierPrefix=["OTHER00000"]),
                         dict(ext, identities={"another"}), dict(ext, ProvisionedDevices=["different"])):
            with self.assertRaises(a.Refused):
                a.select_profiles([exact, mismatch], broadcast="on")
            self.assertEqual(a.select_profiles([exact, mismatch]), (exact, None, "production"))

    def test_private_input(self):
        with tempfile.TemporaryDirectory() as tmp:
            key = Path(tmp) / "access"
            key.write_text(ACCESS + "\n")
            key.chmod(0o600)
            self.assertEqual(a.access_value(key), ACCESS)
            link = Path(tmp) / "symlink"
            link.symlink_to(key)
            with self.assertRaises(OSError):
                a.access_value(link)
            key.chmod(0o644)
            with self.assertRaises(a.Refused):
                a.access_value(key)
            key.chmod(0o600)
            for bad in ("", ACCESS.upper(), ACCESS + "\n\n", "x" * 64, ACCESS[:-1], ACCESS + "0"):
                key.write_text(bad)
                with self.assertRaises(a.Refused):
                    a.access_value(key)

    def test_verify_rejects_unexpected_signature(self):
        local = candidate()
        signed = {k: v for k, v in local.items() if k != "identities"}
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(a, "read_profile", return_value=signed), \
                mock.patch.object(a, "output") as output:
            work = Path(tmp)
            (work / (a.APP + "0")).write_bytes(CERT)
            (work / "Info.plist").write_bytes(plistlib.dumps({"CFBundleVersion":"23", "CFBundleIdentifier":a.APP}))
            ent = {"application-identifier":TEAM + "." + a.APP, "com.apple.developer.team-identifier":TEAM}
            def verify(data):
                output.return_value = plistlib.dumps(data)
                return a.verify_bundle(work, local, a.APP, False, None, work)
            self.assertEqual(verify(ent)[1], KEY)
            for key, value in (("get-task-allow", True), ("aps-environment", "production"),
                               ("application-identifier", TEAM + ".*"), (a.GROUPS, [a.GROUP])):
                with self.assertRaises(a.Refused):
                    verify(dict(ent, **{key:value}))
            (work / (a.APP + "0")).write_bytes(b"wrong")
            with self.assertRaises(a.Refused):
                verify(ent)

    @unittest.skipUnless(os.environ.get("SZCHAT_TEST_ADHOC_RELEASE") == "1", "Optional release archive test")
    def test_unsigned_release(self):
        archive = a.ROOT / "Bridge/target/aarch64-apple-ios/release/libszfriends_ios.a"
        self.assertTrue(archive.is_file(), "Build the ARM64 iOS release archive first")
        with tempfile.TemporaryDirectory(prefix="sz-adhoc-test-") as tmp:
            work = a.stage(Path(tmp))
            access = Path(tmp) / "access"
            access.write_text(secrets.token_hex(32) + "\n")
            access.chmod(0o600)
            value = a.access_value(access)
            subprocess.run([sys.executable, "-B", "prepare.py"], cwd=work, check=True)
            for broadcast, push in [(True, "production"), (False, None)]:
                with self.subTest(broadcast=broadcast):
                    app = candidate(push=broadcast, group=broadcast)
                    extension = candidate(a.EXT, group=True) if broadcast else None
                    selected = a.select_profiles([app, extension] if broadcast else [app])
                    self.assertEqual(selected, (app, extension, push))
                    generate(broadcast, push, app, extension, adhoc_access=value, root=work)
                    derived = Path(tmp) / ("broadcast" if broadcast else "app-only")
                    subprocess.run(["xcodebuild", "-quiet", "-project", "SZMessenger.xcodeproj", "-scheme", "SZMessenger",
                                    "-configuration", "Release", "-derivedDataPath", str(derived), "-destination",
                                    "generic/platform=iOS", "ARCHS=arm64", "CODE_SIGNING_ALLOWED=NO",
                                    "CODE_SIGNING_REQUIRED=NO", "build"], cwd=work, check=True)
                    product = derived / "Build/Products/Release-iphoneos/SZMessenger.app"
                    info = plistlib.loads((product / "Info.plist").read_bytes())
                    self.assertIn('CURRENT_PROJECT_VERSION: "' + info["CFBundleVersion"] + '"', (work / "project.yml").read_text())
                    self.assertEqual(info["SZAdHocAccess"], value)
                    self.assertEqual(info.get("SZPushEnvironment"), push)
                    modes = {"fetch", "audio"} | ({"voip", "remote-notification"} if push else set())
                    self.assertEqual(set(info["UIBackgroundModes"]), modes)
                    self.assertEqual(info["BGTaskSchedulerPermittedIdentifiers"], [a.APP + ".update"])
                    binary = (product / "SZMessenger").read_bytes()
                    self.assertTrue(b"SZChat-ios-adhoc.json" in binary)
                    ext = product / "PlugIns/ScreenBroadcast.appex"
                    self.assertEqual(ext.is_dir(), broadcast)
                    if broadcast:
                        self.assertNotIn("SZAdHocAccess", plistlib.loads((ext / "Info.plist").read_bytes()))
                    self.check_zip(derived, product)
                    print("Unsigned Release verified", info["CFBundleVersion"], "broadcast", broadcast, sorted(modes))

    def check_zip(self, root, product):
        path = a.make_ipa(root, product)
        self.assertEqual(path.stat().st_mode & 0o777, 0o600)
        with zipfile.ZipFile(path) as ipa:
            self.assertFalse(any("/._" in name or "__MACOSX" in name for name in ipa.namelist()))
            self.assertIn("Payload/SZMessenger.app/Info.plist", ipa.namelist())
            self.assertIsNone(ipa.testzip())

    def test_private_ipa_omits_appledouble(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            product = root / "SZMessenger.app"
            product.mkdir()
            (product / "Info.plist").write_bytes(plistlib.dumps({"CFBundleIdentifier":a.APP}))
            embedded = product / "embedded.mobileprovision"
            embedded.write_bytes(b"synthetic")
            for path in (product, embedded):
                subprocess.run(["xattr", "-w", "com.example.test", "metadata", str(path)], check=True)
            self.check_zip(root, product)

    def test_isolated_generation(self):
        app = candidate(push=True, group=True)
        ext = candidate(a.EXT, group=True)
        with tempfile.TemporaryDirectory() as tmp:
            root = a.stage(Path(tmp))
            (root / "Generated").mkdir()
            with self.assertRaises(ValueError):
                generate(app_profile=candidate("*"), adhoc_access=ACCESS, root=root)
            for broadcast in (False, True):
                for push in (None, "production"):
                    generate(broadcast, push, app, ext if broadcast else None, adhoc_access=ACCESS, root=root)
                    manifest = plistlib.loads((root / "Generated/Info.plist").read_bytes())
                    self.assertEqual(manifest["SZAdHocAccess"], ACCESS)
                    self.assertEqual(manifest["BGTaskSchedulerPermittedIdentifiers"], [a.APP + ".update"])
                    self.assertIn("fetch", manifest["UIBackgroundModes"])
                    path = root / "SZMessenger.xcodeproj/project.pbxproj"
                    self.assertNotIn(ACCESS, path.read_text())
                    data = json.loads(subprocess.check_output(["plutil", "-convert", "json", "-o", "-", path]))
                    app_configs = {v["name"]:v["buildSettings"] for v in data["objects"].values()
                                   if v.get("buildSettings", {}).get("PRODUCT_BUNDLE_IDENTIFIER") == a.APP}
                    release = app_configs["Release"]
                    self.assertEqual(release["RUST_PROFILE"], "release")
                    self.assertIn("SZ_ADHOC", release["SWIFT_ACTIVE_COMPILATION_CONDITIONS"])
                    self.assertEqual(release["CODE_SIGN_STYLE"], "Manual")
                    self.assertEqual(release["PROVISIONING_PROFILE_SPECIFIER"], app["UUID"])
                    self.assertNotIn("SZ_ADHOC", str(app_configs["Debug"]))
            generate(root=root)
            self.assertNotIn("SZ_ADHOC", path.read_text())
            regular = plistlib.loads((root / "Generated/Info.plist").read_bytes())
            self.assertNotIn("SZAdHocAccess", regular)
            self.assertNotIn("BGTaskSchedulerPermittedIdentifiers", regular)
            self.assertEqual(regular["UIBackgroundModes"], ["audio"])


if __name__ == "__main__":
    unittest.main()
