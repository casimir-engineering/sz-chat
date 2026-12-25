#!/usr/bin/env python3
"""Sign private iOS ad hoc releases and mirror their encrypted GitHub assets.

Publish only SZChat-ios-adhoc.json and SZChat-ios-adhoc.enc. Use explicit
static routes with caching, directory listings and request-path logs disabled.
"""
import argparse
import base64
from datetime import datetime, timezone
import fcntl
import hashlib
import hmac
import io
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import stat
import subprocess
import tempfile
import time
from urllib.parse import quote
import zipfile

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization as pem
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.ciphers.aead import AESGCM
from cryptography.hazmat.primitives.serialization import pkcs7

import mirror
from package_release import open_regular_file, sync_directory
from protocol import MAX_ARTIFACT, MAX_BUILD, MAX_MANIFEST, encode, unique_fields

ORIGINS = ("https://friends.meerkat.orgabots.com", "https://friends-iroh.numberslabs.com")
MANIFEST = "SZChat-ios-adhoc.json"
ASSET = "SZChat-ios-adhoc.enc"
BUNDLE = "app.shenzhen.messenger"
HEX64 = re.compile(r"[0-9a-f]{64}")
ALGORITHM = ec.ECDSA(hashes.SHA256())


class Refused(ValueError):
    """Only fixed non-sensitive diagnostics are allowed on the CLI."""


def require(condition, message="invalid iOS update"):
    if not condition:
        raise Refused(message)


def read(path, limit, private=False):
    with open_regular_file(path) as stream:
        st = os.fstat(stream.fileno())
        if private:
            require(st.st_uid == os.getuid() and not st.st_mode & 0o077 and st.st_nlink == 1,
                    "use private, owner-only input files")
        data = stream.read(limit + 1)
    require(0 < len(data) <= limit, "file outside permitted size")
    return data


def write(path, data, mode=0o600):
    with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, mode), "wb") as f:
        f.write(data)
        f.flush()
        os.fchmod(f.fileno(), mode)
        os.fsync(f.fileno())


def init(access_file, encryption_key):
    require(access_file.resolve() != encryption_key.resolve(), "use separate private files")
    write(access_file, os.urandom(32).hex().encode() + b"\n")
    try:
        write(encryption_key, os.urandom(32))
    except Exception:
        access_file.unlink()
        raise


def credentials(access_file, encryption_key):
    access = read(access_file, 65, True)
    key = read(encryption_key, 32, True)
    require(re.fullmatch(rb"[0-9a-f]{64}\n", access) and len(key) == 32, "invalid private files")
    access = access[:-1].decode("ascii")
    require(not hmac.compare_digest(bytes.fromhex(access), key), "use independent secrets")
    return access, key


def validate(m):
    require(type(m) is dict and set(m) == {"schema", "platform", "bundle", "build", "version",
                                          "size", "sha256", "expires"})
    require(type(m["schema"]) is int and m["schema"] == 1 and m["platform"] == "ios-adhoc")
    require(m["bundle"] == BUNDLE and valid_version(m["version"]))
    for name, maximum in (("build", MAX_BUILD), ("size", MAX_ARTIFACT), ("expires", 253402300799)):
        require(type(m[name]) is int and 1 <= m[name] <= maximum)
    require(type(m["sha256"]) is str and HEX64.fullmatch(m["sha256"]))


def unseal(envelope):
    require(0 < len(envelope) <= MAX_MANIFEST)
    fields = json.loads(envelope.decode(), object_pairs_hook=unique_fields)
    require(type(fields) is dict and set(fields) == {"payload", "signature"})
    payload = base64.b64decode(fields["payload"], validate=True)
    signature = base64.b64decode(fields["signature"], validate=True)
    public = pem.load_pem_public_key(read(mirror.KEY, 4096))
    require(isinstance(public, ec.EllipticCurvePublicKey) and isinstance(public.curve, ec.SECP256R1))
    public.verify(signature, payload, ALGORITHM)
    m = json.loads(payload.decode(), object_pairs_hook=unique_fields)
    validate(m)
    return m, payload


def fresh(m, clock=time.time):
    require(m["expires"] > int(clock()), "signed update expired")


def run(*args):
    return subprocess.run(args, check=True, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL, timeout=90).stdout


def profile(path, work):
    # Check the CMS signature, then constrain its signer to Apple's system
    # roots independently of user-added trust settings.
    signer = work / "signer.pem"
    data = run("/usr/bin/openssl", "smime", "-verify", "-binary", "-inform", "DER",
               "-in", path, "-noverify", "-signer", signer)
    certs = x509.load_pem_x509_certificates(signer.read_bytes())
    require(len(certs) == 1)
    leaf = certs[0]
    names = leaf.subject.get_attributes_for_oid(x509.NameOID.COMMON_NAME)
    require(len(names) == 1 and "Provisioning Profile Signing" in names[0].value)
    chain = pkcs7.load_der_pkcs7_certificates(path.read_bytes())
    roots = x509.load_pem_x509_certificates(run(
        "/usr/bin/security", "find-certificate", "-a", "-p", "-c", "Apple Root CA",
        "/System/Library/Keychains/SystemRootCertificates.keychain"))
    require(roots)
    args = ["/usr/bin/security", "verify-cert", "-L", "-N", "-q", "-p", "basic"]
    for i, cert in enumerate([leaf] + [c for c in chain if c != leaf and c.issuer != c.subject] + roots):
        path = work / f"cert{i}.der"
        write(path, cert.public_bytes(pem.Encoding.DER))
        args.extend(["-r" if cert in roots else "-c", path])
    run(*args)
    return plistlib.loads(data)


def signed_bundle(bundle, work):
    run("/usr/bin/codesign", "--verify", "--deep", "--strict", "-R",
        "=anchor apple generic and certificate leaf[field.1.2.840.113635.100.6.1.4] exists",
        bundle)
    ent = plistlib.loads(run("/usr/bin/codesign", "-d", "--extract-certificates=" + str(work / "leaf"),
                             "--entitlements", "-", "--xml", bundle))
    leaf = (work / "leaf0").read_bytes()
    issued = profile(bundle / "embedded.mobileprovision", work)
    return issued, ent, leaf, int(x509.load_der_x509_certificate(leaf).not_valid_after_utc.timestamp())


# The app's extensions, each with the group it shares with the app.
EXTENSIONS = {"ScreenBroadcast.appex": (".ScreenBroadcast", "group.app.shenzhen.messenger.screen"),
              "ChatNotifications.appex": (".Notifications", "group.app.shenzhen.messenger.notifications")}


def verify_profiles(app, extensions, work):
    expires = []
    common = None
    identity = None
    shared = {EXTENSIONS[e.name][1] for e in extensions}
    bundles = [(app, BUNDLE, shared)]
    bundles += [(e, BUNDLE + EXTENSIONS[e.name][0], {EXTENSIONS[e.name][1]}) for e in extensions]
    for bundle, identifier, groups in bundles:
        temp = work / identifier
        temp.mkdir()
        issued, ent, leaf, end = signed_bundle(bundle, temp)
        allowed = issued["Entitlements"]
        devices = issued.get("ProvisionedDevices")
        require("iOS" in issued["Platform"] and type(devices) is list and devices and
                all(type(d) is str and d.strip() for d in devices) and
                issued.get("ProvisionsAllDevices", False) is False and
                allowed.get("get-task-allow") is False and ent.get("get-task-allow", False) is False,
                "expected registered-device distribution profiles")
        common = set(devices) if common is None else common.intersection(devices)
        require(common, "no shared registered device")
        team, = issued["TeamIdentifier"]
        prefix, = issued["ApplicationIdentifierPrefix"]
        app_id = prefix + "." + identifier
        require(leaf in issued["DeveloperCertificates"] and identity in (None, (team, prefix, leaf)),
                "inconsistent distribution signer")
        identity = (team, prefix, leaf)
        require(allowed["application-identifier"] == ent["application-identifier"] == app_id and
                ent["com.apple.developer.team-identifier"] == team, "wrong signing identity")
        require(allowed.get("aps-environment") in (None, "production") and
                ent.get("aps-environment") in (None, allowed.get("aps-environment")),
                "development push entitlement")
        require(all(groups <= set(e.get("com.apple.security.application-groups", [])) for e in (ent, allowed)),
                "missing app group")
        date = issued["ExpirationDate"]
        require(isinstance(date, datetime))
        expires.extend([int(date.replace(tzinfo=timezone.utc).timestamp()), end])
    return min(expires)


def valid_version(value):
    return type(value) is str and len(value) <= 64 and re.fullmatch(r"[0-9]+(\.[0-9]+){0,2}", value)


def inspect_ipa(raw, access, signing=False):
    with zipfile.ZipFile(io.BytesIO(raw)) as z:
        names = set()
        entries = z.infolist()
        require(0 < len(entries) <= 20_000 and sum(e.file_size for e in entries) <= 4 * MAX_ARTIFACT)
        app = "Payload/SZMessenger.app"
        extensions = {f"{app}/PlugIns/{name}": BUNDLE + about[0] for name, about in EXTENSIONS.items()
                      if f"{app}/PlugIns/{name}/Info.plist" in z.namelist()}
        allowed = {app, *extensions}
        for e in entries:
            name = e.filename.removesuffix("/")
            parts = name.split("/")
            require(e.filename == e.orig_filename and "\\" not in name and
                    (name in ("Payload", app) or name.startswith(app + "/")) and
                    all(p not in ("", "..", ".") for p in parts) and name.casefold() not in names and
                    not e.flag_bits & 1 and stat.S_IFMT(e.external_attr >> 16) in
                    (0, stat.S_IFDIR if e.is_dir() else stat.S_IFREG), "unsafe IPA entry")
            names.add(name.casefold())
            require(all("/".join(parts[:i+1]) in allowed for i, p in enumerate(parts)
                        if p.casefold().endswith((".app", ".appex"))))
            if name.endswith(".mobileprovision"):
                require(name.rpartition("/")[0] in allowed and name.endswith("/embedded.mobileprovision"))
        build = version = None
        for root in sorted(allowed):
            info = z.getinfo(root + "/Info.plist")
            require(info.file_size <= 1024 * 1024 and root + "/embedded.mobileprovision" in z.namelist())
            meta = plistlib.loads(z.read(info))
            identifier = extensions.get(root, BUNDLE)
            short = meta["CFBundleShortVersionString"]
            require(meta["CFBundleIdentifier"] == identifier and valid_version(short) and version in (None, short))
            number = meta["CFBundleVersion"]
            require(type(number) is str and re.fullmatch(r"[1-9][0-9]{0,9}", number) and
                    int(number) <= MAX_BUILD and build in (None, int(number)))
            build, version = int(number), short
            if root == app:
                require(hmac.compare_digest(meta.get("SZAdHocAccess", ""), access), "IPA access mismatch")
        if not signing:
            return build, version
        with tempfile.TemporaryDirectory(prefix="szchat-adhoc-") as tmp:
            work = Path(tmp)
            for e in entries:
                path = work / e.filename
                if e.is_dir():
                    path.mkdir(parents=True, exist_ok=True)
                    continue
                path.parent.mkdir(parents=True, exist_ok=True)
                with z.open(e) as src, path.open("xb") as dest:
                    shutil.copyfileobj(src, dest)
                path.chmod(0o700 if (e.external_attr >> 16) & 0o111 else 0o600)
            return build, version, verify_profiles(work / app, [work / e for e in sorted(extensions)], work)


def pack(ipa, key, stage, access_file, encryption_key, expires=None, clock=time.time):
    for secret in (ipa, key, access_file, encryption_key):
        require(stage.resolve() not in secret.resolve().parents, "keep private files outside the publish directory")
    access, aes = credentials(access_file, encryption_key)
    raw = read(ipa, MAX_ARTIFACT, True)
    build, version, limit = inspect_ipa(raw, access, signing=True)
    m = dict(schema=1, platform="ios-adhoc", bundle=BUNDLE, build=build, version=version,
             size=len(raw), sha256=hashlib.sha256(raw).hexdigest(),
             expires=limit if expires is None else min(limit, expires))
    validate(m)
    fresh(m, clock)
    signer = pem.load_pem_private_key(read(key, 16 * 1024, True), password=None)
    require(isinstance(signer, ec.EllipticCurvePrivateKey) and isinstance(signer.curve, ec.SECP256R1))
    payload = encode(m)
    signature = signer.sign(payload, ALGORITHM)
    envelope = encode(dict(payload=base64.b64encode(payload).decode(),
                           signature=base64.b64encode(signature).decode()))
    unseal(envelope)
    nonce = os.urandom(12)
    encrypted = nonce + AESGCM(aes).encrypt(nonce, raw, payload)
    stage.mkdir(parents=True, exist_ok=True)
    require(not stage.is_symlink())
    with tempfile.TemporaryDirectory(dir=stage) as tmp:
        work = Path(tmp)
        write(work / ASSET, encrypted)
        write(work / MANIFEST, envelope)
        os.link(work / ASSET, stage / ASSET)
        try:
            os.link(work / MANIFEST, stage / MANIFEST)
        except Exception:
            (stage / ASSET).unlink()
            raise
    sync_directory(stage)
    return m


def decrypt(stage, m, payload, access, aes, clock):
    fresh(m, clock)
    data = read(stage / ASSET, m["size"] + 28)
    require(len(data) == m["size"] + 28)
    raw = AESGCM(aes).decrypt(data[:12], data[12:], payload)
    require(len(raw) == m["size"] and hashlib.sha256(raw).hexdigest() == m["sha256"])
    require(inspect_ipa(raw, access) == (m["build"], m["version"]))
    return raw


def verify(stage, access_file, encryption_key, clock=time.time, output=None):
    access, aes = credentials(access_file, encryption_key)
    m, payload = unseal(read(stage / MANIFEST, MAX_MANIFEST))
    decrypt(stage, m, payload, access, aes, clock)
    if output is not None:
        require(stage.resolve() not in output.resolve().parents, "invite must be outside the upload directory")
        write(output, "".join(url(origin, access, m) + "index.html\n" for origin in ORIGINS).encode())
    return m


def url(origin, access, m):
    require(origin in ORIGINS)
    return f"{origin}/sz-chat/ios/{access}/{m['build']}/{m['sha256']}/"


def pages(origin, access, m):
    base = url(origin, access, m)
    href = "itms-services://?action=download-manifest&amp;url=" + quote(base + "manifest.plist", safe="")
    html = f"""<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="referrer" content="no-referrer">
<meta http-equiv="Cache-Control" content="private, no-store">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>Install SZ Chat</title>
<style>body{{font:17px system-ui;text-align:center;padding:15vh 1rem;color-scheme:light dark}}
a{{display:inline-block;padding:.8em 1.5em;border-radius:1em;background:#096aa4;color:white;text-decoration:none}}</style>
</head><body><h1>SZ Chat</h1><p>Version {m['version']} · Build {m['build']}</p>
<a rel="noreferrer" href="{href}">Install on iPhone</a>
<p>Open in Safari on a registered device. Keep this link private.</p></body></html>
"""
    item = {"assets": [{"kind": "software-package", "url": base + "SZChat.ipa"}],
            "metadata": {"bundle-identifier": BUNDLE, "bundle-version": str(m["build"]),
                         "kind": "software", "title": "SZ Chat"}}
    return {"index.html": html.encode(), "manifest.plist": plistlib.dumps({"items": [item]})}


def folder(path):
    # The static server needs traversal only. No directory listing.
    path.mkdir(mode=0o710, exist_ok=True)
    info = path.lstat()
    require(stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid(), "unsafe mirror directory")
    path.chmod(0o710)


def discard(base, keep=None):
    # Only the dedicated ios tree is managed here. Do not follow any links.
    for cap in base.iterdir():
        if not HEX64.fullmatch(cap.name):
            continue
        require(stat.S_ISDIR(cap.lstat().st_mode))
        if keep is None or cap not in keep.parents:
            shutil.rmtree(cap)
            continue
        for build in cap.iterdir():
            require(stat.S_ISDIR(build.lstat().st_mode) and build.name.isdecimal())
            if build != keep.parent:
                shutil.rmtree(build)
                continue
            for digest in build.iterdir():
                require(stat.S_ISDIR(digest.lstat().st_mode) and HEX64.fullmatch(digest.name))
                if digest != keep:
                    shutil.rmtree(digest)


def publish_files(temp, dest, contents, gid):
    temp.mkdir()
    for name, data in contents.items():
        file = temp / name
        write(file, data, 0o640)
        if file.stat().st_gid != gid:
            os.chown(file, -1, gid)
    if temp.stat().st_gid != gid:
        os.chown(temp, -1, gid)
    temp.chmod(0o710)
    sync_directory(temp)
    if dest.exists() or dest.is_symlink():
        # A repeat pull also repairs a corrupted file, without removing the
        # complete directory while an iPhone may be reading it.
        folder(dest)
        for name in contents:
            os.replace(temp / name, dest / name)
        sync_directory(dest)
    else:
        os.replace(temp, dest)
    sync_directory(dest.parent)


def pull(root, origin, access_file, encryption_key, *, staging=None, clock=time.time, download=mirror.fetch):
    require(origin in ORIGINS)
    root = root.resolve()
    staging = (staging or root.parent).resolve()
    require(root != staging and root not in staging.parents, "stage outside the web root")
    for secret in (access_file, encryption_key):
        require(root not in secret.resolve().parents, "keep secrets outside the web root")
    if not root.exists():
        folder(root)
    base = root / "ios"
    folder(base)
    latest = base / "latest"
    folder(latest)
    public = latest / MANIFEST
    marker = base / ".last"
    fd = os.open(base / ".lock", os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
    with os.fdopen(fd, "r+b") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        # Retain a signed high-water mark even after removing an expired IPA.
        priors = [unseal(read(p, MAX_MANIFEST))[0] for p in (marker, public) if p.exists() or p.is_symlink()]
        if priors and not marker.exists():
            # Restoring only the public feed must not forget the build number
            # when this pull withdraws an expired release during an outage.
            write(marker, read(public, MAX_MANIFEST))
            sync_directory(base)
        if priors and any(old["expires"] <= int(clock()) for old in priors):
            public.unlink(missing_ok=True)
            discard(base)
        with tempfile.TemporaryDirectory(prefix=".ios-", dir=staging) as pending:
            stage = Path(pending)
            require(stage.stat().st_dev == base.stat().st_dev, "stage on the mirror filesystem")
            access, aes = credentials(access_file, encryption_key)
            download(MANIFEST, stage / MANIFEST, MAX_MANIFEST)
            envelope = read(stage / MANIFEST, MAX_MANIFEST)
            m, payload = unseal(envelope)
            fresh(m, clock)
            for old in priors:
                require(m["build"] > old["build"] or m == old, "refusing rollback or reissued build")
            dest = base / access / str(m["build"]) / m["sha256"]
            bundle = dest / "SZChat.ipa"
            for path in (dest.parent.parent, dest.parent, dest):
                require(not path.is_symlink())
            cached = False
            if priors and m in priors and bundle.is_file() and not bundle.is_symlink():
                if (bundle.stat().st_size == m["size"] and bundle.stat().st_mode & 0o777 == 0o640
                        and bundle.stat().st_nlink == 1):
                    data = read(bundle, m["size"])
                    if hashlib.sha256(data).hexdigest() == m["sha256"]:
                        require(inspect_ipa(data, access) == (m["build"], m["version"]))
                        cached = True
                    del data
            if not cached:
                download(ASSET, stage / ASSET, m["size"] + 28)
                raw = decrypt(stage, m, payload, access, aes, clock)
            fresh(m, clock)
            folder(dest.parent.parent)
            folder(dest.parent)
            contents = pages(origin, access, m)
            if not cached:
                contents["SZChat.ipa"] = raw
            write(stage / "last", envelope)
            os.replace(stage / "last", marker)
            sync_directory(base)
            publish_files(stage / "private", dest, contents, dest.parent.stat().st_gid)
            publish_files(stage / "public", latest, {MANIFEST: envelope}, latest.stat().st_gid)
            discard(base, dest)
            return m


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    for command in ("init", "pack", "verify", "invite", "pull"):
        p = commands.add_parser(command)
        p.add_argument("--access-file", type=Path, required=True)
        p.add_argument("--encryption-key", type=Path, required=True)
        if command in ("pack", "verify", "invite"):
            p.add_argument("--stage", type=Path, required=True)
        if command == "pack":
            p.add_argument("--ipa", type=Path, required=True)
            p.add_argument("--key", type=Path, required=True, help="offline release signing PEM")
            p.add_argument("--expires", type=int, help="optional earlier UTC expiry in Unix seconds")
        if command == "invite":
            p.add_argument("--output", type=Path, required=True)
        if command == "pull":
            p.add_argument("--root", type=Path, required=True, help="directory mapped to /sz-chat/")
            p.add_argument("--origin", choices=ORIGINS, required=True)
            p.add_argument("--staging", type=Path, help="non-web same-filesystem directory (default root parent)")
    args = vars(parser.parse_args(argv))
    action = args.pop("command")
    try:
        m = {"init": init, "pack": pack, "verify": verify, "pull": pull, "invite": verify}[action](**args)
        print("Private files initialized" if m is None else f"Verified iOS ad hoc build {m['build']}")
    except Refused as error:
        parser.exit(1, f"iOS update: {error}\n")
    except Exception:
        # Exception strings may contain a capability URL, archive member or private path.
        parser.exit(1, "iOS update failed. Check inputs, signatures, permissions and connectivity.\n")


if __name__ == "__main__":
    os.umask(0o077)
    main()
