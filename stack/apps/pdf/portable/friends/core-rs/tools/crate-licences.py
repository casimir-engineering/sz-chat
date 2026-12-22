#!/usr/bin/env python3
"""The licences of every third-party crate a release build of szfriends-helper links, as one text file.

usage: crate-licences.py <workspace Cargo.toml> <target triple> <output file> [cargo command...]

The crates are `cargo tree -p szfriends-helper -e normal` for the target, with the helper's default features (the
build that ships; build dependencies such as cc are tools, not shipped). For each one: its name, version, licence
expression and repository from `cargo metadata`, then the licence and notice files it carries (LICENSE*, LICENCE*,
COPYING*, NOTICE*, at its root and one level below, where -sys crates keep the C library's own). A text already
printed for another crate is named instead of repeated. The workspace's own crates are left out. Run by
service/helper/rust-bundle.mk after the cargo build, so every source is in cargo's registry.

CRATE_LICENCES_PACKAGE names another crate of the workspace instead (szfriends-android for the Android library,
android/tools/package.sh)."""

import hashlib
import json
import os
import re
import subprocess
import sys

NAMES = re.compile(r"^(licen[cs]e|copying|notice)", re.IGNORECASE)


def run(cargo, *args):
    return subprocess.run(cargo + list(args), check=True, capture_output=True, text=True).stdout


def licence_files(directory):
    """Licence and notice files at the crate's root, then in each directory just below it."""
    found = [os.path.join(directory, n) for n in sorted(os.listdir(directory)) if NAMES.match(n)]
    for sub in sorted(os.listdir(directory)):
        path = os.path.join(directory, sub)
        if sub.startswith(".") or sub in ("target", "tests", "benches") or not os.path.isdir(path):
            continue
        found += [os.path.join(path, n) for n in sorted(os.listdir(path))
                  if NAMES.match(n) and os.path.isfile(os.path.join(path, n))]
    return [f for f in found if os.path.isfile(f)]


def main():
    if len(sys.argv) < 4:
        sys.exit(__doc__)
    manifest, triple, output = sys.argv[1:4]
    cargo = sys.argv[4:] or ["cargo"]
    package = os.environ.get("CRATE_LICENCES_PACKAGE", "szfriends-helper")
    tree = run(cargo, "tree", "--manifest-path", manifest, "--locked", "-p", package, "-e", "normal",
               "--target", triple, "--prefix", "none", "-f", "{p}")
    wanted = set()
    for line in tree.splitlines():
        parts = line.replace(" (*)", "").split()
        if len(parts) >= 2 and parts[1].startswith("v") and len(parts) == 2:  # registry crates only: no "(path)"
            wanted.add((parts[0], parts[1][1:]))
    metadata = json.loads(run(cargo, "metadata", "--manifest-path", manifest, "--locked", "--format-version", "1",
                              "--filter-platform", triple))
    packages = {(p["name"], p["version"]): p for p in metadata["packages"] if p.get("source")}
    missing = sorted(wanted - packages.keys())
    if missing:
        sys.exit(f"crate-licences: no metadata for {missing}")
    seen = {}
    what = "Rust helper" if package == "szfriends-helper" else package
    out = [f"Shenzhen Friends ({what}): third-party Rust crates and the C libraries they build",
           "", f"{len(wanted)} crates, from Cargo.lock, for {triple}.", ""]
    for key in sorted(wanted, key=lambda k: (k[0].lower(), k[1])):
        package = packages[key]
        out.append("=" * 100)
        out.append(f"{package['name']} {package['version']}")
        out.append(f"Licence: {package.get('license') or package.get('license_file') or 'not stated'}")
        if package.get("repository"):
            out.append(f"Source: {package['repository']}")
        files = licence_files(os.path.dirname(package["manifest_path"]))
        if not files:
            out.append("(no licence file in the crate: the licence named above, whose standard text applies)")
        for path in files:
            with open(path, "rb") as handle:
                text = handle.read().decode("utf-8", "replace").strip()
            digest = hashlib.sha256(text.encode()).hexdigest()
            relative = os.path.relpath(path, os.path.dirname(package["manifest_path"]))
            if digest in seen:
                out.append(f"--- {relative}: the same text as {seen[digest]}")
                continue
            seen[digest] = f"{package['name']} {package['version']} ({relative})"
            out.append(f"--- {relative}")
            out.append(text)
        out.append("")
    with open(output, "w", encoding="utf-8") as handle:
        handle.write("\n".join(out) + "\n")


if __name__ == "__main__":
    main()
