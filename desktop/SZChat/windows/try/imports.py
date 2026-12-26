"""Which DLLs every program and library of SZ Chat asks for, in two versions, and whether each comes with it.

imports.py <earlier installer> <later installer>"""

import os
import pathlib
import shutil
import subprocess
import sys
import time

import pefile

home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "SZ Chat"


def look(installer):
    subprocess.run([installer, "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"], check=True)
    time.sleep(4)
    subprocess.run([str(home / "SZ Chat.exe"), "--quit"], timeout=30)
    time.sleep(4)
    ours = {p.name.lower() for p in home.rglob("*") if p.is_file()}
    asked = {}
    for path in sorted(home.rglob("*")):
        if path.suffix.lower() not in (".exe", ".dll") or path.name.startswith("unins"):
            continue
        file = pefile.PE(str(path), fast_load=True)
        file.parse_data_directories([pefile.DIRECTORY_ENTRY[n] for n in ("IMAGE_DIRECTORY_ENTRY_IMPORT", "IMAGE_DIRECTORY_ENTRY_DELAY_IMPORT")])
        now = {e.dll.decode().lower() for e in getattr(file, "DIRECTORY_ENTRY_IMPORT", [])}
        late = {e.dll.decode().lower() for e in getattr(file, "DIRECTORY_ENTRY_DELAY_IMPORT", [])}
        asked[path.name] = now, late
        file.close()
    return ours, asked


first, second = look(sys.argv[1]), look(sys.argv[2])
for (ours, asked), name in ((first, "earlier"), (second, "later")):
    for program in ("SZ Chat.exe", "szchat-helper.exe"):
        now, late = asked[program]
        print("RESULT", name, program, "with it:", sorted((now | late) & ours), flush=True)
        print("RESULT", name, program, "from Windows:", sorted(now - ours), "only when needed:", sorted(late - ours), flush=True)
    rest = {}
    for program, (now, late) in asked.items():
        for dll in (now | late) - ours:
            rest.setdefault(dll, []).append(program)
    print("RESULT", name, "all that Windows has to have:", sorted(rest), flush=True)
for program in sorted(set(first[1]) | set(second[1])):
    if first[1].get(program) != second[1].get(program):
        a, b = first[1].get(program, (set(), set())), second[1].get(program, (set(), set()))
        print("RESULT different:", program, "new:", sorted((b[0] | b[1]) - (a[0] | a[1])), "gone:", sorted((a[0] | a[1]) - (b[0] | b[1])), flush=True)
print("RESULT files new:", sorted(second[0] - first[0]), "gone:", sorted(first[0] - second[0]), flush=True)
os._exit(0)
