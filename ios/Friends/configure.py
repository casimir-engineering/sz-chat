"""Generate the local Xcode project without storing developer IDs in source."""
import json
from pathlib import Path
import plistlib
import re
import subprocess
import sys
import tempfile

GROUP = "group.app.shenzhen.messenger.screen"
GROUPS = "com.apple.security.application-groups"

def signing(profile, identities):
    # Xcode rejects manual overrides for its own profiles, including the
    # managed wildcard used by app-only development builds.
    if profile.get("IsXcodeManaged"):
        return {"CODE_SIGN_STYLE":"Automatic", "CODE_SIGN_IDENTITY":"Apple Development"}
    return {"CODE_SIGN_STYLE":"Manual", "CODE_SIGN_IDENTITY":sorted(identities)[0],
            "PROVISIONING_PROFILE_SPECIFIER":profile["UUID"]}

def generate(broadcast=False, push=None, app_profile=None, extension_profile=None, *, adhoc_access=None, root=None):
    source = Path(__file__).resolve().parent
    root = Path(root).resolve() if root else source
    if adhoc_access is not None:
        if (root == source or not re.fullmatch("[a-f0-9]{64}", adhoc_access)
                or push not in (None, "production") or not app_profile
                or broadcast != bool(extension_profile)
                or app_profile["Entitlements"]["application-identifier"].partition(".")[2] != "app.shenzhen.messenger"
                or (extension_profile and extension_profile["Entitlements"]["application-identifier"].partition(".")[2]
                    != "app.shenzhen.messenger.ScreenBroadcast")
                or any(p.get("IsXcodeManaged") or p["Entitlements"].get("get-task-allow") is not False
                       for p in (app_profile, extension_profile) if p)):
            raise ValueError("Ad hoc builds require isolated staging and manual distribution profiles")
    derived = root / "DerivedData"
    derived.mkdir(exist_ok=True)
    app_settings = {}
    targets = {"SZMessenger":{"settings":{"base":app_settings}}}
    spec = {"include":["project-broadcast.yml" if broadcast else "project.yml"],"targets":targets}
    if push:
        if push not in ("development","production"):
            raise ValueError("Invalid APNs environment")
        entitlements = {"aps-environment":push}
        if broadcast:
            entitlements[GROUPS] = [GROUP]
        ent_path = derived / "CallCapabilities.entitlements"
        ent_path.write_bytes(plistlib.dumps(entitlements))
        app_settings["CODE_SIGN_ENTITLEMENTS"] = str(ent_path.relative_to(root))
        targets["SZMessenger"]["info"] = {"properties":{
            "SZPushEnvironment":push,
            "UIBackgroundModes":["voip","remote-notification"]
        }}
    if app_profile:
        identities = app_profile["identities"].copy()
        if extension_profile:
            identities &= extension_profile["identities"]
        app_settings.update(signing(app_profile,identities))
    if extension_profile:
        if not broadcast or not app_profile:
            raise ValueError("Extension signing requires a broadcast build")
        targets["ScreenBroadcast"] = {"settings":{"base":signing(extension_profile,identities)}}
    if adhoc_access is not None:
        app = targets["SZMessenger"]
        app["settings"]["configs"] = {"Release": {
            "SWIFT_ACTIVE_COMPILATION_CONDITIONS":"$(inherited) SZ_ADHOC",
            "RUST_PROFILE":"release",
        }}
        properties = app.setdefault("info", {}).setdefault("properties", {})
        properties.setdefault("UIBackgroundModes", []).append("fetch")
        properties["BGTaskSchedulerPermittedIdentifiers"] = ["app.shenzhen.messenger.update"]
    with tempfile.NamedTemporaryFile("w",dir=root,suffix=".yml",prefix=".features-") as overlay:
        json.dump(spec,overlay)
        overlay.flush()
        subprocess.run(["xcodegen","generate","--spec",overlay.name],check=True,cwd=root)
    info = plistlib.loads((root/"Generated"/"Info.plist").read_bytes())
    expected = {"audio","voip","remote-notification"} if push else {"audio"}
    if adhoc_access is not None:
        expected.add("fetch")
        if info.get("BGTaskSchedulerPermittedIdentifiers") != ["app.shenzhen.messenger.update"]:
            raise RuntimeError("Unexpected background task configuration")
        # Keep the access value out of the spec, Xcode build settings and command line.
        info["SZAdHocAccess"] = adhoc_access
        (root/"Generated"/"Info.plist").write_bytes(plistlib.dumps(info))
    elif "SZAdHocAccess" in info or "BGTaskSchedulerPermittedIdentifiers" in info:
        raise RuntimeError("Unexpected ad hoc configuration")
    if set(info["UIBackgroundModes"]) != expected or info.get("SZPushEnvironment") != push:
        raise RuntimeError("Unexpected call wake configuration")

if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[1] not in ("0","1") or sys.argv[2] not in ("0","1"):
        sys.exit("Usage: python3 configure.py BROADCAST_0_OR_1 PUSH_0_OR_1")
    generate(sys.argv[1] == "1","development" if sys.argv[2] == "1" else None)
