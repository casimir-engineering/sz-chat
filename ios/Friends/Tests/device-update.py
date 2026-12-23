"""Run with python3 -B Tests/device-update.py. No iPhone, signing identity or Keychain required."""
import hashlib
import importlib.util
import json
from pathlib import Path
import plistlib
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
spec = importlib.util.spec_from_file_location("updates", ROOT / "device-update.py")
updates = importlib.util.module_from_spec(spec)
spec.loader.exec_module(updates)
device = updates.device
UDID = "00000000-AAAAAAAAAAAAAAAA"
TARGET = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"


class UpdateTests(unittest.TestCase):
    def setUp(self):
        self.phones = [{"identifier": TARGET, "hardwareProperties": {"udid": UDID, "platform": "iOS",
                        "deviceType": "iPhone", "reality": "physical"}, "connectionProperties": {"pairingState": "paired"}}]
        self.apps = [{"bundleIdentifier": device.APP, "bundleVersion": "9", "appClip": False}]
        self.installs = 0
        self.readback = "10"
        self.mock(updates.subprocess, "run", self.respond)
        self.mock(updates, "stage", lambda root, udid: (root / "SZMessenger.app", 10, "TEAM"))

    def mock(self, target, name, value):
        p = patch.object(target, name, value)
        p.start()
        self.addCleanup(p.stop)

    def respond(self, command, **options):
        self.assertEqual(command[:2], ["xcrun", "devicectl"])
        if command[2:4] == ["list", "devices"]:
            result = {"devices": self.phones}
        else:
            self.assertEqual(command[command.index("--device") + 1], TARGET)
            if command[2:5] == ["device", "info", "apps"]:
                self.assertIn("--no-include-default-apps", command)
                self.assertEqual(command[command.index("--bundle-id") + 1], device.APP)
                result = {"apps": self.apps}
            else:
                self.assertEqual(command[2:5], ["device", "install", "app"])
                self.installs += 1
                self.apps[0]["bundleVersion"] = self.readback
                result = {}
        output = Path(command[command.index("--json-output") + 1])
        output.write_text(json.dumps({"info": {"outcome": "success"}, "result": result}))

    def test_newer_only(self):
        self.assertIn("Verified", updates.update(UDID))
        self.assertIn("No update", updates.update(UDID))
        self.apps[0]["bundleVersion"] = "100"
        self.assertIn("No update", updates.update(UDID))
        self.assertEqual(self.installs, 1)

    def test_no_installs_on_ambiguous_target(self):
        for target in ("", "Phone", "00000000-BBBBBBBBBBBBBBBB"):
            with self.assertRaises(updates.Refused):
                updates.update(target)
        self.phones *= 2
        with self.assertRaises(updates.Refused):
            updates.update(UDID)
        self.phones.pop()
        self.phones[0]["connectionProperties"]["pairingState"] = "unpaired"
        with self.assertRaises(updates.Refused):
            updates.update(UDID)
        self.assertEqual(self.installs, 0)

    def test_new_device_schema_and_conflicts(self):
        phone = self.phones[0]
        phone["properties"] = {"hardware": phone.pop("hardwareProperties"), "connection": phone.pop("connectionProperties")}
        self.assertEqual(updates.paired(UDID), TARGET)
        phone["hardwareProperties"] = {"udid": "different"}
        with self.assertRaises(updates.Refused):
            updates.update(UDID)
        self.assertEqual(self.installs, 0)

    def test_rejects_missing_or_wrong_app(self):
        app = self.apps[0]
        for rows in ([], [app, app], [dict(app, bundleIdentifier="other")], [dict(app, isDeveloperApp=False)],
                     [dict(app, teamIdentifier="other")], [dict(app, appClip=True)],
                     [dict(app, bundleVersion="9.1")], [dict(app, bundleVersion="")]):
            self.apps = rows
            with self.assertRaises(updates.Refused):
                updates.update(UDID)
        self.assertEqual(self.installs, 0)

    def test_readback_required(self):
        self.readback = "9"
        with self.assertRaises(updates.Refused):
            updates.update(UDID)
        self.assertEqual(self.installs, 1)

    def test_foreground_watch_only_reacts_to_changed_stage(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "synthetic.ipa"
            path.touch()
            self.mock(updates, "PACKAGE", path)
            self.mock(sys, "argv", ["device-update.py", "--udid", UDID, "--watch"])
            with patch("builtins.print"), patch.object(updates.time, "sleep", side_effect=[None, KeyboardInterrupt]):
                with self.assertRaises(KeyboardInterrupt):
                    updates.main()
            self.assertEqual(self.installs, 1)


class PrivateStageTests(unittest.TestCase):
    def test_local_profile_and_signature_required(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / "fake.ipa"
            with zipfile.ZipFile(path, "w") as archive:
                archive.writestr("Payload/SZMessenger.app/Info.plist", plistlib.dumps(
                    {"CFBundleIdentifier": device.APP, "CFBundleVersion": "10"}))
                archive.writestr("Payload/SZMessenger.app/friends-id-words-v1.txt", "example")
            path.chmod(0o600)
            embedded = {"UUID": "local", "ApplicationIdentifierPrefix": ["TEAM"], "ProvisionedDevices": [UDID],
                        "Entitlements": {}, "TeamIdentifier": ["TEAM"]}
            local = dict(embedded, identities={hashlib.sha1(b"test").hexdigest().upper()})

            def fake(*command):
                if command[0] == "ditto":
                    with zipfile.ZipFile(path) as z:
                        z.extractall(command[-1])
                elif command[:2] == ("codesign", "-d"):
                    if command[2].startswith("--extract-certificates="):
                        Path(command[2].split("=", 1)[1] + "0").write_bytes(b"test")
                    return plistlib.dumps({"application-identifier": "TEAM." + device.APP, "get-task-allow": True})
                else:
                    self.assertEqual(command[:4], ("codesign", "--verify", "--deep", "--strict"))

            with patch.object(updates, "PACKAGE", path), patch.object(device, "output", fake), \
                    patch.object(device, "available_profiles", return_value=[local]), \
                    patch.object(device, "read_profile", return_value=embedded):
                for mode in ("valid", "other-device", "wrong-signer"):
                    destination = root / mode
                    destination.mkdir()
                    if mode == "valid":
                        self.assertEqual(updates.stage(destination, UDID)[1:], (10, "TEAM"))
                    else:
                        if mode == "wrong-signer":
                            local["identities"] = {"OTHER"}
                        with self.assertRaises(updates.Refused):
                            updates.stage(destination, "other" if mode == "other-device" else UDID)


if __name__ == "__main__":
    unittest.main()
