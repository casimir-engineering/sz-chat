"""Synthetic provisioning compatibility checks. Does not open the Keychain."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
import device
from configure import signing

def profile(bundle, team="one", devices=("a",), groups=True, identity="cert", push=False):
    ent = {"application-identifier":team+"."+bundle}
    if groups:
        ent[device.GROUPS] = [device.GROUP]
    if push:
        ent["aps-environment"] = "development"
    return {"UUID":bundle,"Entitlements":ent,"TeamIdentifier":[team],
            "ApplicationIdentifierPrefix":[team],"ProvisionedDevices":devices,
            "identities":{identity},"ExpirationDate":1}

app = profile(device.APP,push=True)
ext = profile(device.EXT)
plain = profile("*",groups=False)
managed = signing(dict(plain,IsXcodeManaged=True),{"cert"})
assert managed == {"CODE_SIGN_STYLE":"Automatic","CODE_SIGN_IDENTITY":"Apple Development"}
assert signing(app,{"cert"})["PROVISIONING_PROFILE_SPECIFIER"] == app["UUID"]
assert device.select_profiles([plain]) == (plain,None,None)
assert device.select_profiles([plain,app,ext]) == (app,ext,"development")
assert device.select_profiles([app,ext],broadcast="off") == (app,None,"development")
assert device.select_profiles([app,ext],push="off") == (app,ext,None)
for mismatch in [profile(device.EXT,team="other"),profile(device.EXT,devices=("b",)),
                 profile(device.EXT,identity="another"),profile(device.EXT,groups=False),profile("*")]:
    assert device.select_profiles([app,mismatch])[1] is None
    try:
        device.select_profiles([app,mismatch],broadcast="on")
        raise AssertionError("Required broadcast must fail closed without matching profiles")
    except SystemExit:
        pass
print("App-only fallback, explicit push/broadcast and mismatched App Group profiles passed")
