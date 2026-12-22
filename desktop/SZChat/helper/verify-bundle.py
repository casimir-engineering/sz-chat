"""Compare a signed SZ Chat bundle with Cargo's current helper output.

Run after packaging or pass an installed app as the second argument.
Signing changes the helper's bytes but preserves its Mach-O UUID.
"""
from pathlib import Path
import plistlib
import shlex
import subprocess
import sys


def verify_signatures(app, helper, identifier):
    subprocess.run(["codesign", "--verify", "--deep", "--strict", app], check=True)
    if identifier == "app.shenzhen.szchat.local":
        return
    if identifier != "app.shenzhen.szchat":
        raise SystemExit("Unexpected bundle identifier")
    teams = set()
    for path, expected in [(app, identifier), (helper, identifier + ".helper")]:
        output = subprocess.check_output(["codesign", "-dv", "--verbose=4", path],
                                         stderr=subprocess.STDOUT, text=True)
        fields = dict(line.split("=", 1) for line in output.splitlines() if "=" in line)
        team = fields.get("TeamIdentifier")
        if (fields.get("Identifier") != expected or not team or team == "not set"
                or "Authority=Developer ID Application:" not in output):
            raise SystemExit(f"Unexpected signing identity for {path}")
        teams.add(team)
    if len(teams) != 1:
        raise SystemExit("SZ Chat and its helper have different signing teams")


def uuid(path):
    output = subprocess.check_output(["xcrun", "dwarfdump", "--uuid", path], text=True)
    ids = {line.split()[1] for line in output.splitlines() if line.startswith("UUID: ")}
    if not ids:
        raise SystemExit(f"Missing Mach-O UUID in {path}")
    return ids


def verify(output, app):
    binary = output.with_name(output.name + "-helper") / "release/szchat-helper"
    # Cargo's .d includes transitively imported Friends modules outside desktop/.
    # A previous bundle can otherwise still pass --version and codesign.
    sources = binary.with_suffix(".d").read_text().splitlines()[0].split(": ", 1)[1]
    built = binary.stat().st_mtime_ns
    for source in map(Path, shlex.split(sources, comments=False)):
        if source.suffix == ".rs" and (not source.is_file() or source.stat().st_mtime_ns > built):
            raise SystemExit(f"Rebuild SZ Chat. Its helper predates a change to {source}")
    contents = app / "Contents"
    helper = contents / "MacOS/szchat-helper"
    if uuid(binary) != uuid(helper):
        raise SystemExit(f"{app} contains a different helper from the current Cargo build")
    info = plistlib.loads((contents / "Info.plist").read_bytes())
    verify_signatures(app, helper, info["CFBundleIdentifier"])
    version = info["CFBundleShortVersionString"].encode("ascii")
    build = int(info["CFBundleVersion"])
    # Same fixed-width record as szfriends-helper/build.rs.
    stamp = b"\0SZF-HELPER-STAMP-1\0" + version.ljust(24, b"\0") + b"%020d" % build
    if stamp not in helper.read_bytes():
        raise SystemExit(f"{app} helper stamp does not match the app version and build")
    print(f"Verified SZ Chat helper build {build} in {app}")


if __name__ == "__main__":
    verify(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
