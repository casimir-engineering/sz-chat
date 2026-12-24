"""SZ Chat v1 release feed file format."""

import base64
import binascii
import json
import re

EXTENSIONS = {"android-arm64": "apk", "macos-arm64": "zip", "windows-x64": "exe"}
OPTIONAL = {"windows-x64"}  # a release may come without it
ASSETS = {
    f"SZChat-{platform}.{suffix}": platform
    for platform, extension in EXTENSIONS.items()
    for suffix in ("json", extension)
}
MAX_BUILD = 2_147_483_647
MAX_MANIFEST = 16 * 1024
MAX_ARTIFACT = 256 * 1024 * 1024
CHUNK = 128 * 1024


def artifact_name(platform, build):
    if platform not in EXTENSIONS or type(build) is not int or not 1 <= build <= MAX_BUILD:
        raise ValueError("invalid platform or build")
    return f"{build}.{EXTENSIONS[platform]}"


def validate(release):
    fields = {"schema", "platform", "build", "version", "size", "sha256", "file", "notes"}
    if not isinstance(release, dict) or set(release) != fields:
        raise ValueError("invalid release fields")
    if type(release["schema"]) is not int or release["schema"] != 1:
        raise ValueError("unsupported release schema")
    if release["file"] != artifact_name(release["platform"], release["build"]):
        raise ValueError("invalid artifact filename")
    version = release["version"]
    if not isinstance(version, str) or not 1 <= len(version) <= 64 or not version.isprintable() or not version.strip():
        raise ValueError("invalid release version")
    if type(release["size"]) is not int or not 1 <= release["size"] <= MAX_ARTIFACT:
        raise ValueError("invalid artifact size")
    if not isinstance(release["sha256"], str) or not re.fullmatch(r"[0-9a-f]{64}", release["sha256"]):
        raise ValueError("invalid artifact digest")
    notes = release["notes"]
    if not isinstance(notes, str) or len(notes) > 1000 or any(
        not char.isprintable() and char not in "\n\t" for char in notes
    ):
        raise ValueError("invalid release notes")


def encode(obj):
    return json.dumps(obj, ensure_ascii=False, separators=(",", ":")).encode("utf-8")


def unique_fields(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate JSON field")
        result[key] = value
    return result


def unpack(envelope, platform):
    if not 1 <= len(envelope) <= MAX_MANIFEST:
        raise ValueError("invalid manifest size")
    try:
        wrapper = json.loads(envelope.decode("utf-8"), object_pairs_hook=unique_fields)
        if not isinstance(wrapper, dict) or set(wrapper) != {"payload", "signature"}:
            raise ValueError("invalid manifest envelope")
        payload = base64.b64decode(wrapper["payload"], validate=True)
        signature = base64.b64decode(wrapper["signature"], validate=True)
        release = json.loads(payload.decode("utf-8"), object_pairs_hook=unique_fields)
        validate(release)
        if release["platform"] != platform or not 8 <= len(signature) <= 72:
            raise ValueError("invalid manifest platform or signature length")
    except (binascii.Error, TypeError, RecursionError) as exc:
        raise ValueError("invalid manifest encoding") from exc
    return release, payload, signature
