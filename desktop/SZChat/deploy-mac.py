#!/usr/bin/env python3
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile


def run(*args):
    result = subprocess.run(args, text=True, capture_output=True)
    if result.returncode:
        sys.exit(result.stderr or result.stdout or f"{args[0]} failed")
    return result.stdout.strip()


def signing_identity(listing, requested):
    # Require an exact keychain identity. Do not let codesign pick the
    # first fuzzy match or silently replace an expired signer with ad hoc.
    identities = re.findall(
        r'^\s*\d+\) ([0-9A-Fa-f]{40}) "Developer ID Application: [^"]+"',
        listing, re.MULTILINE)
    if requested:
        identities = [value for value in identities if value.upper() == requested.upper()]
    if len(identities) != 1:
        sys.exit("Select one valid Developer ID Application identity by setting "
                 "SZCHAT_SIGN_IDENTITY to its fingerprint from security find-identity -v -p codesigning.")
    return identities[0]


def requirement(path):
    info = subprocess.run(["codesign", "-d", "-r-", path], text=True,
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT, check=True)
    for line in info.stdout.splitlines():
        line = line.removeprefix("# ")
        if line.startswith("designated => "):
            return line.removeprefix("designated => ")
    sys.exit(f"Missing designated requirement for {path}")


def verify_update(bundle, previous):
    # The first migration replaces ad hoc signatures. After that the app
    # and the process using CoreBluetooth must each keep their identity.
    for relative in (Path("."), Path("Contents/MacOS/szchat-helper")):
        signed = bundle / relative
        current = requirement(signed)
        if "cdhash" in current or "certificate leaf[subject.OU]" not in current:
            sys.exit(f"Expected a stable team signature on {signed}")
        for old in previous:
            if not old.is_dir():
                continue
            prior = requirement(old / relative)
            if prior.startswith("cdhash "):
                continue
            if prior != current:
                sys.exit(f"Signing identity changed from {old / relative}. Refusing to replace it.")


def check_macho(binary, contents):
    libs = contents / "Frameworks"
    paths = run("otool", "-L", binary).splitlines()[1:]
    changes = []
    for line in paths:
        ref = line.strip().split(" (compatibility version")[0]
        if ref.startswith(("/System/Library/", "/usr/lib/")):
            continue
        if ref.startswith("@loader_path/"):
            path = binary.parent / ref.removeprefix("@loader_path/")
        elif ref.startswith("@executable_path/"):
            path = contents / "MacOS" / ref.removeprefix("@executable_path/")
        elif ref.startswith("@rpath/"):
            path = libs / ref.removeprefix("@rpath/")
        else:
            if binary.is_relative_to(libs) and Path(ref).name == binary.name:
                path = binary
                changes += ["-id", "@rpath/" + str(binary.relative_to(libs))]
            else:
                sys.exit(f"External dependency {ref} in {binary}")
        if not path.is_file() or not path.resolve().is_relative_to(contents.resolve()):
            sys.exit(f"Unresolved dependency {ref} in {binary}")

    commands = run("otool", "-l", binary)
    rpaths = re.findall(r"cmd LC_RPATH\s+cmdsize \d+\s+path (.*?) \(offset", commands)
    for path in rpaths:
        if path.startswith("/"):
            changes += ["-delete_rpath", path]
    if binary == contents / "MacOS/SZ Chat" and "@executable_path/../Frameworks" not in rpaths:
        changes += ["-add_rpath", "@executable_path/../Frameworks"]
    if changes:
        run("install_name_tool", *changes, binary)
    return max((tuple(map(int, v.split("."))) for v in re.findall(r"\bminos ([\d.]+)", commands)), default=(0,))


def sign(bundle, identity):
    # The hardened runtime refuses libraries that this team did not sign. Nested code comes first.
    # Only the app opens the microphone and the camera; the helper gets no entitlement.
    contents = bundle / "Contents"
    helper = contents / "MacOS/szchat-helper"
    code = sorted((contents / "Frameworks").glob("*.dylib")) + sorted((contents / "Frameworks").glob("*.framework"))
    code += sorted((contents / "PlugIns").glob("*/*.dylib"))
    base = ["codesign", "--force", "--sign", identity, "--options", "runtime",
            "--timestamp=none" if identity == "-" else "--timestamp"]
    run(*base, *code)
    run(*base, *(["--identifier", "app.shenzhen.szchat.helper"] if identity != "-" else []), helper)
    entitlements = plistlib.loads(Path(__file__).with_name("SZChat.entitlements").read_bytes())
    if identity == "-":
        # An ad hoc signature has no team, so macOS would refuse the app's own Qt. Only for the isolated test build.
        entitlements["com.apple.security.cs.disable-library-validation"] = True
    with tempfile.NamedTemporaryFile(suffix=".plist") as file:
        file.write(plistlib.dumps(entitlements))
        file.flush()
        run(*base, "--entitlements", file.name, bundle)
    run("codesign", "--verify", "--strict", "--deep", bundle)


def deploy(output, tool, stage):
    target = output / "SZ Chat.app"
    bundle = stage / target.name
    shutil.copytree(output / "native" / target.name, bundle, symlinks=True)
    contents = bundle / "Contents"
    run(tool, bundle, "-no-codesign")
    libs = contents / "Frameworks"
    frameworks = sorted(libs.glob("*.framework"))
    plugins = sorted((contents / "PlugIns").glob("*/*.dylib"))
    if not (contents / "PlugIns/platforms/libqcocoa.dylib").is_file():
        sys.exit("Qt Cocoa platform plugin is missing.")
    dylibs = sorted(libs.glob("*.dylib"))
    helper = contents / "MacOS/szchat-helper"
    files = [helper, contents / "MacOS/SZ Chat"] + plugins + dylibs
    files += [(framework / framework.stem).resolve() for framework in frameworks]
    minimum = max(check_macho(binary, contents) for binary in files)
    plist = contents / "Info.plist"
    metadata = plistlib.loads(plist.read_bytes())
    metadata["LSMinimumSystemVersion"] = ".".join(map(str, minimum))
    plist.write_bytes(plistlib.dumps(metadata))
    local = metadata["CFBundleIdentifier"] == "app.shenzhen.szchat.local"
    identity = "-" if local else signing_identity(
        run("security", "find-identity", "-v", "-p", "codesigning"),
        os.environ.get("SZCHAT_SIGN_IDENTITY"))
    sign(bundle, identity)
    if not local:
        verify_update(bundle, [target, Path("/Applications/SZ Chat.app")])
    if target.exists():
        os.rename(target, stage / "previous.app")
    os.rename(bundle, target)
    print(f"Built {target} for macOS {metadata['LSMinimumSystemVersion']} or later")


if __name__ == "__main__":
    output = Path(sys.argv[1]).resolve()
    with tempfile.TemporaryDirectory(dir=output) as tmp:
        deploy(output, sys.argv[2], Path(tmp))
