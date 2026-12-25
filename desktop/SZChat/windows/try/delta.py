"""How much an update would weigh that brings only what changed: from the installed files of one version to those of the next.

delta.py <earlier installer> <later installer>"""

import os
import pathlib
import subprocess
import sys
import tarfile
import time

home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat"


def files(installer, name):
    subprocess.run([installer, "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"], check=True)
    time.sleep(5)
    subprocess.run([str(home / "SZ Chat.exe"), "--quit"], timeout=30)
    time.sleep(4)
    listed = sorted(p for p in home.rglob("*") if p.is_file())
    print("RESULT", name, len(listed), "files,", sum(p.stat().st_size for p in listed), "bytes, beside the program:", [p.name for p in listed if p.name.startswith("unins")])
    with tarfile.open(name, "w") as out:
        for p in listed:
            if not p.name.startswith("unins"):
                info = out.gettarinfo(p, str(p.relative_to(home)))
                info.mtime = 0
                with open(p, "rb") as data:
                    out.addfile(info, data)
    return {str(p.relative_to(home)): p.read_bytes() for p in listed}


one, two = files(sys.argv[1], "one.tar"), files(sys.argv[2], "two.tar")
print("RESULT changed:", [(n, len(b)) for n, b in two.items() if one.get(n) != b], "gone:", sorted(set(one) - set(two)))
for name, more in (("whole", []), ("only what changed", ["--patch-from=one.tar"])):
    subprocess.run(["zstd", "-12", "--long=28", "--zstd=wlog=28,clog=26,hlog=25,slog=6", *more, "two.tar", "-f", "-o", "out.zst"], check=True)
    print("RESULT", name + ":", pathlib.Path("out.zst").stat().st_size, "bytes; the installer:", pathlib.Path(sys.argv[2]).stat().st_size, flush=True)
