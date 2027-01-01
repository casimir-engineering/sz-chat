#!/usr/bin/env python3
"""Prepare and verify signed SZ Chat assets for a GitHub release."""

import argparse
import base64
import hashlib
import os
from pathlib import Path
import stat
import subprocess
import tempfile

import deltas
from protocol import (CHUNK, EXTENSIONS, FULL_PACKAGE_ONLY, MAX_ARTIFACT, MAX_MANIFEST, OPTIONAL, ROOMY_MANIFEST,
                      artifact_name, delta_name, encode, unpack, validate)


def openssl(*args, data=None):
    return subprocess.run(
        ["openssl", *args], input=data, stdout=subprocess.PIPE, check=True
    ).stdout


def check_public_key(public_key):
    detail = openssl("pkey", "-pubin", "-in", public_key, "-text", "-noout")
    if b"ASN1 OID: prime256v1" not in detail.splitlines():
        raise ValueError("the release key must use named-curve P-256")


def open_regular_file(path):
    descriptor = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    stream = os.fdopen(descriptor, "rb")
    if not stat.S_ISREG(os.fstat(descriptor).st_mode):
        stream.close()
        raise ValueError(f"not a regular file: {path}")
    return stream


def verified_manifest(path, platform, public_key):
    with open_regular_file(path) as stream:
        envelope = stream.read(MAX_MANIFEST + 1)
    release, payload, signature = unpack(envelope, platform)
    with tempfile.TemporaryDirectory(prefix="szchat-signature-") as temporary:
        signature_path = Path(temporary) / "signature"
        signature_path.write_bytes(signature)
        openssl("dgst", "-sha256", "-verify", public_key, "-signature", signature_path, data=payload)
    return release, envelope


def fingerprint(source, target=None, limit=MAX_ARTIFACT):
    digest = hashlib.sha256()
    size = 0
    with open_regular_file(source) as stream:
        for chunk in iter(lambda: stream.read(CHUNK), b""):
            size += len(chunk)
            if size > limit:
                raise ValueError("artifact exceeds the expected size")
            digest.update(chunk)
            if target is not None:
                target.write(chunk)
    return size, digest.hexdigest()


def sync_directory(path):
    directory = os.open(path, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(directory)
    finally:
        os.close(directory)


def sync_file(stream):
    os.fchmod(stream.fileno(), 0o644)
    stream.flush()
    os.fsync(stream.fileno())


def files(stage, platform):
    return stage / f"SZChat-{platform}.json", stage / f"SZChat-{platform}.{EXTENSIONS[platform]}"


def prepare(stage, key, public_key, platform, build, version, source, notes, previous, bases=None, unpacked=None):
    filename = artifact_name(platform, build)
    if platform in FULL_PACKAGE_ONLY and (bases is not None or unpacked is not None):
        raise ValueError("platform supports only full packages")
    if previous is not None:
        prior, _ = verified_manifest(files(previous, platform)[0], platform, public_key)
        if build <= prior["build"]:
            raise ValueError(f"build must be greater than {prior['build']}")
    stage.mkdir(parents=True, exist_ok=True)
    manifest_path, artifact_path = files(stage, platform)
    if manifest_path.exists():
        raise ValueError(f"manifest already packaged for {platform}")

    with tempfile.TemporaryDirectory(prefix=".package-", dir=stage) as temporary:
        pending = Path(temporary)
        with (pending / "artifact").open("xb") as target:
            size, digest = fingerprint(source, target)
            sync_file(target)
        release = {
            "schema": 1,
            "platform": platform,
            "build": build,
            "version": version,
            "size": size,
            "sha256": digest,
            "file": filename,
            "notes": notes,
        }
        entries, target, made = [], None, []
        if bases is not None:
            try:
                entries, target, made = deltas.make(platform, pending / "artifact", build, bases, pending / "deltas", unpacked)
            except (OSError, ValueError, subprocess.CalledProcessError) as exc:
                # The apps then fetch the whole package, as before.
                why = getattr(exc, "stderr", None) or str(exc)
                print(f"No differences for {platform}:", " ".join((why.decode(errors="replace") if isinstance(why, bytes) else why).split()), flush=True)
        while True:
            if entries:
                release["deltas"] = entries
                if target:
                    release["target"] = target
            validate(release)
            payload = encode(release)
            signature = openssl("dgst", "-sha256", "-sign", key, data=payload)
            envelope = encode({
                "payload": base64.b64encode(payload).decode("ascii"),
                "signature": base64.b64encode(signature).decode("ascii"),
            })
            if len(envelope) <= ROOMY_MANIFEST:
                break
            if not entries:
                raise ValueError(f"the manifest for {platform} has {len(envelope)} bytes")
            entries, made = entries[:-1], made[:-1]
            release.pop("deltas"), release.pop("target", None)
        with (pending / "manifest").open("xb") as target:
            target.write(envelope)
            sync_file(target)
        verified_manifest(pending / "manifest", platform, public_key)
        try:
            os.link(pending / "artifact", artifact_path)
        except FileExistsError:
            if fingerprint(artifact_path, limit=size) != (size, digest):
                raise ValueError(f"a different artifact already exists for {platform}")
        for entry, path in zip(entries, made):
            os.chmod(path, 0o644)
            os.replace(path, stage / delta_name(platform, entry["from"]))
            print(f"{platform} from build {entry['from']}: {entry['size']:,} instead of {size:,} bytes", flush=True)
        sync_directory(stage)
        os.link(pending / "manifest", manifest_path)
        sync_directory(stage)


def verify(stage, public_key, platform):
    manifest_path, artifact_path = files(stage, platform)
    release, _ = verified_manifest(manifest_path, platform, public_key)
    if fingerprint(artifact_path, limit=release["size"]) != (release["size"], release["sha256"]):
        raise ValueError(f"{platform} artifact does not match its signed manifest")
    for entry in release.get("deltas", []):
        if fingerprint(stage / delta_name(platform, entry["from"]), limit=entry["size"]) != (entry["size"], entry["sha256"]):
            raise ValueError(f"{platform} difference from build {entry['from']} does not match its signed manifest")
    return release


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage", required=True, type=Path, help="flat release asset directory")
    parser.add_argument("--verify", action="store_true", help="verify packaged assets using the public PEM")
    parser.add_argument("--public-key", type=Path, help="P-256 public PEM for verification")
    parser.add_argument("--previous", type=Path, help="previous release asset directory for monotonicity check")
    parser.add_argument("--key", type=Path, help="offline P-256 private PEM for packaging")
    parser.add_argument("--platform", choices=EXTENSIONS)
    parser.add_argument("--build", type=int)
    parser.add_argument("--version")
    parser.add_argument("--artifact", type=Path)
    parser.add_argument("--notes")
    parser.add_argument("--bases", type=Path, help="earlier packages of this platform, named by build, to make differences from")
    args = parser.parse_args()
    try:
        if args.verify:
            if not args.public_key or any(
                item is not None for item in (args.key, args.build, args.version, args.artifact, args.notes, args.previous)
            ):
                parser.error("--verify needs --public-key and can optionally select --platform")
            check_public_key(args.public_key)
            there = [p for p in EXTENSIONS if p not in OPTIONAL or files(args.stage, p)[0].exists()]
            for platform in (args.platform,) if args.platform else there:
                release = verify(args.stage, args.public_key, platform)
                print(f"Verified {platform} build {release['build']}")
            return
        if args.public_key or not args.key or not args.platform or args.build is None or not args.version or not args.artifact:
            parser.error("packaging needs --key, --platform, --build, --version and --artifact")
        with tempfile.TemporaryDirectory(prefix="szchat-release-key-") as temporary:
            public_key = Path(temporary) / "public.pem"
            public_key.write_bytes(openssl("pkey", "-in", args.key, "-pubout"))
            check_public_key(public_key)
            prepare(args.stage, args.key, public_key, args.platform, args.build, args.version,
                    args.artifact, args.notes or "", args.previous, args.bases)
            print(f"Packaged {args.platform} build {args.build}")
    except (OSError, ValueError, subprocess.CalledProcessError) as exc:
        parser.exit(1, f"package release: {exc}\n")


if __name__ == "__main__":
    main()
