"""SZ Chat v1 release feed file format."""

import base64
import binascii
import json
import re

EXTENSIONS = {"android-arm64": "apk", "macos-arm64": "zip", "windows-x64": "exe", "linux-x64": "AppImage"}
OPTIONAL = {"windows-x64", "linux-x64"}
FULL_PACKAGE_ONLY = {"linux-x64"}
ASSETS = {
    f"SZChat-{platform}.{suffix}": platform
    for platform, extension in EXTENSIONS.items()
    for suffix in ("json", extension)
}
MAX_BUILD = 2_147_483_647
MAX_MANIFEST = 16 * 1024
MAX_ARTIFACT = 256 * 1024 * 1024
CHUNK = 128 * 1024
# Differences from earlier builds. Released apps refuse a manifest above MAX_MANIFEST, so it must stay well below.
DELTA_FORMAT = "zstd-patch-1"
MAX_DELTAS = 5
ROOMY_MANIFEST = 12_000


def artifact_name(platform, build):
    if platform not in EXTENSIONS or type(build) is not int or not 1 <= build <= MAX_BUILD:
        raise ValueError("invalid platform or build")
    return f"{build}.{EXTENSIONS[platform]}"


def delta_name(platform, build):
    artifact_name(platform, build)
    return f"SZChat-{platform}-from-{build}.zst"


def sized(value):
    return (type(value["size"]) is int and 1 <= value["size"] <= MAX_ARTIFACT * 2
            and isinstance(value["sha256"], str) and re.fullmatch(r"[0-9a-f]{64}", value["sha256"]))


def validate_deltas(release):
    """The two optional fields: "deltas", and "target" when they lead to something else than the package itself."""
    if release["platform"] in FULL_PACKAGE_ONLY and ("deltas" in release or "target" in release):
        raise ValueError("platform supports only full packages")
    deltas = release.get("deltas", [])
    if not isinstance(deltas, list) or len(deltas) > MAX_DELTAS:
        raise ValueError("invalid list of differences")
    for delta in deltas:
        if not isinstance(delta, dict) or set(delta) != {"format", "from", "from_sha256", "size", "sha256"}:
            raise ValueError("invalid difference fields")
        if (delta["format"] != DELTA_FORMAT or type(delta["from"]) is not int or not 1 <= delta["from"] < release["build"]
                or not isinstance(delta["from_sha256"], str) or not re.fullmatch(r"[0-9a-f]{64}", delta["from_sha256"])
                or not sized(delta) or delta["size"] >= release["size"]):
            raise ValueError("invalid difference")
    if len({delta["from"] for delta in deltas}) != len(deltas):
        raise ValueError("two differences from one build")
    if "target" in release and (not isinstance(release["target"], dict) or set(release["target"]) != {"size", "sha256"}
                                or not sized(release["target"])):
        raise ValueError("invalid target of the differences")


def validate(release):
    fields = {"schema", "platform", "build", "version", "size", "sha256", "file", "notes"}
    if not isinstance(release, dict) or set(release) - {"deltas", "target"} != fields:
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
    validate_deltas(release)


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
