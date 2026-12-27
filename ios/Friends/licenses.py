"""The license texts of the Rust packages in the app, in the form of the library's ACKNOWLEDGEMENTS.txt."""
import json
import re
import subprocess
from pathlib import Path

BRIDGE = Path("Bridge")
GAP = "\n\n\n"


def output(*command):
    return subprocess.run(command, cwd=BRIDGE, check=True, capture_output=True, text=True).stdout


def built_in():
    """Name and version of every package that is linked into the iPhone app."""
    lines = output("cargo", "tree", "--locked", "--offline", "--target", "aarch64-apple-ios", "-e", "normal", "--prefix", "none", "-f", "{p}")
    return {tuple(line.split()[:2]) for line in lines.splitlines() if line.strip()}


def texts(folder, both=False):
    """The package's own files. Of two licenses to choose from, MIT is the one used; `both` if all of them apply."""
    # ring's own file points to those of the code it took over.
    files = sorted(f for f in folder.iterdir() if f.is_file() and re.match(r"(?i)(licen[sc]e|copying|copyright|notice|unlicense)", f.name))
    files += [f for name in ("src/polyfill/once_cell/LICENSE-MIT", "third_party/fiat/LICENSE") if (f := folder / name).is_file()]
    if both:
        return [f.read_text(errors="replace").strip() for f in files]
    mit = [f for f in files if re.search(r"(?i)mit", f.name)]
    extra = [f for f in files if re.match(r"(?i)(copyright|notice)", f.name) and f not in mit]
    return [f.read_text(errors="replace").strip() for f in (mit + extra if mit else files)]


MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE."""


def entries():
    wanted, missing, parts = built_in(), [], []
    packages = json.loads(output("cargo", "metadata", "--locked", "--offline", "--format-version", "1"))["packages"]
    project = {}
    for p in packages:
        if p["repository"] and p["repository"] not in project and (found := texts(Path(p["manifest_path"]).parent)):
            project[p["repository"]] = found
    for p in sorted(packages, key=lambda p: (p["name"].lower(), p["version"])):
        if (p["name"], "v" + p["version"]) not in wanted or p["name"].startswith("szfriends-"):
            continue
        folder = Path(p["manifest_path"]).parent
        found = texts(folder, " AND " in (p["license"] or ""))
        if "IJG" in (p["license"] or ""):
            if p["name"] != "jpeg-encoder":
                raise SystemExit(f'{p["name"]} {p["version"]}: read the IJG terms first')
            found.insert(0, "This software is based in part on the work of the Independent JPEG Group.")
        # Some packages carry no file of their own: then the one of the same project, or who made it and the text they name.
        if not found:
            found = project.get(p["repository"], [])
        if not found:
            missing.append(p["name"])
            if "MIT" not in (p["license"] or ""):
                raise SystemExit(f'{p["name"]} {p["version"]}: no license text')
            found = ["Copyright (c) " + (", ".join(p["authors"]) or f'the {p["name"]} authors'), MIT]
        head = [f'{p["name"]} {p["version"]}', p["repository"] or p["homepage"] or "", "License: " + (p["license"] or "see below")]
        parts.append("\n".join(line for line in head if line) + "\n\n" + re.sub(r"\n{3,}", "\n\n", "\n\n".join(found)))
    # The shapes of the bubbles and of the moving record button (prepare.py).
    telegram = ["Telegram for iOS", "https://github.com/TelegramMessenger/Telegram-iOS", "License: GNU General Public License, version 2 or later",
                "The source of SZ Chat: https://github.com/casimir-engineering/sz-chat"]
    parts.insert(0, "\n".join(telegram) + "\n\n" + re.sub(r"\n{3,}", "\n\n", Path("GPL-2.0.txt").read_text().replace("\f", "").strip("\n")))
    return parts, missing


if __name__ == "__main__":
    parts, missing = entries()
    print(len(parts), "packages,", sum(map(len, parts)), "characters; without a file of their own:", len(missing), " ".join(missing))
