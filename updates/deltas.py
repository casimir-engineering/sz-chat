"""What changed since earlier builds, so that an app does not fetch the whole package again.

Each difference is one zstd frame made with the earlier build as its prefix (zstd --patch-from). Android's is between the
two APKs. A ZIP hides what stayed the same, so for the Mac it is between the unpacked apps, each written into one file by
tree(). The app writes its installed copy the same way, and the signed digest says whether it is really that build.
On Windows it leads from the installed files to the installer without packing, which the app then runs. Both come from the
build (windows/package.ps1): deltas.py FOLDER FILE writes the first.
"""
from concurrent.futures import ThreadPoolExecutor
import hashlib
import os
from pathlib import Path
import struct
import subprocess
import sys

from protocol import CHUNK, DELTA_FORMAT, MAX_DELTAS, delta_name

EARLIER = {"android-arm64": "apk", "macos-arm64": "zip", "windows-x64": "tree"}
# As small as level 19 or smaller, in 3 seconds instead of 40: large tables find the same places in the earlier build.
SETTINGS = ("-12", "--long=28", "--zstd=wlog=28,clog=26,hlog=25,slog=6")


def tree(root, out):
    """An app folder as one file, the same bytes for the same contents: names, contents, links, and what may be run."""
    names = [os.path.relpath(os.path.join(folder, name), root)
             # Windows' installer makes no empty folders, so there only files count.
             for folder, folders, files in os.walk(root) for name in ([] if os.name == "nt" else folders) + files]
    with open(out, "xb") as target:
        target.write(b"SZTREE1\n")
        for name in sorted(names, key=lambda name: os.fsencode(name.replace(os.sep, "/"))):
            path, raw = os.path.join(root, name), os.fsencode(name.replace(os.sep, "/"))
            if os.path.islink(path):
                kind, data = 2, os.fsencode(os.readlink(path))
            elif os.path.isdir(path):
                kind, data = 3, b""
            else:
                kind, data = int(os.name != "nt" and os.stat(path).st_mode & 0o100 != 0), Path(path).read_bytes()
            target.write(struct.pack("<BHQ", kind, len(raw), len(data)) + raw + data)


def measure(path):
    digest = hashlib.sha256()
    with open(path, "rb") as stream:
        for chunk in iter(lambda: stream.read(CHUNK), b""):
            digest.update(chunk)
    return {"size": os.path.getsize(path), "sha256": digest.hexdigest()}


def together(installer, other):
    """Whether this file beside the Windows installer is from the very same build, by the sums that package.ps1 wrote."""
    try:
        sums = {name: digest for digest, name in (line.split() for line in installer.with_name("SZChat-windows-x64.sums").read_text().splitlines())}
        return all(sums[name] == measure(installer.with_name(there))["sha256"]
                   for name, there in (("SZChat-windows-x64.exe", installer.name), (other, other)))
    except (OSError, ValueError, KeyError):
        return False


def plain(platform, package, folder):
    """The form in which two builds are compared."""
    if platform != "macos-arm64":
        return package
    folder.mkdir()
    subprocess.run(["ditto", "-x", "-k", package, folder / "app"], check=True, capture_output=True)
    tree(folder / "app/SZ Chat.app", folder / "tree")
    return folder / "tree"


def make(platform, package, build, bases, folder, unpacked=None):
    """Entries for the manifest, what they lead to (None: the package itself), and the files, newest build first."""
    earlier = sorted((p for p in bases.glob("*." + EARLIER[platform]) if p.stem.isdigit() and int(p.stem) < build),
                     key=lambda p: int(p.stem), reverse=True)[:MAX_DELTAS]
    if not earlier or (platform == "windows-x64" and not unpacked):
        return [], None, []
    folder.mkdir()
    target = unpacked or plain(platform, package, folder / "new")
    result = measure(target)

    def one(base):
        start = plain(platform, base, folder / base.stem)
        made, back = folder / delta_name(platform, int(base.stem)), folder / (base.stem + ".back")
        subprocess.run(["zstd", "-q", *SETTINGS, "--no-check", f"--patch-from={start}", target, "-o", made], check=True, capture_output=True)
        subprocess.run(["zstd", "-q", "-d", "--long=28", f"--patch-from={start}", made, "-o", back], check=True, capture_output=True)
        if measure(back) != result:
            raise ValueError(f"the difference from build {base.stem} does not lead to build {build}")
        back.unlink()
        return {"format": DELTA_FORMAT, "from": int(base.stem), "from_sha256": measure(start)["sha256"], **measure(made)}, made

    with ThreadPoolExecutor(max_workers=MAX_DELTAS) as pool:
        done = [(entry, made) for entry, made in pool.map(one, earlier) if entry["size"] * 2 < os.path.getsize(package)]
    return [entry for entry, _ in done], (None if target == package else result), [made for _, made in done]


if __name__ == "__main__":
    tree(sys.argv[1], sys.argv[2])
