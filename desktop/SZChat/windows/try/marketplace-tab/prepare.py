"""Apply the generic marketplace patch to the disposable Windows trial source."""

from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import sys


HERE = Path(__file__).resolve().parent
PATCH = HERE / "qt-marketplace.json"
PATCH_SHA = "35420294e41b0df7798cb4b02e01c6ac815a4f039268deee7c655a1cd4fe5cdc"


def replace_once(source, old, new):
    if source.count(old) != 1:
        raise RuntimeError("Unexpected marketplace fixture source")
    return source.replace(old, new, 1)


def main():
    if len(sys.argv) != 2 or os.environ.get("GITHUB_ACTIONS") != "true" or os.environ.get("RUNNER_OS") != "Windows":
        raise RuntimeError("Requires the isolated Windows runner")
    trial = Path(sys.argv[1]).resolve(strict=True)
    scratch = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True) / "szchat-marketplace-tab"
    if trial != (scratch / "source").resolve(strict=True) or not trial.is_relative_to(scratch):
        raise RuntimeError("Trial sources must be inside the disposable runner")
    content = "".join(json.loads(PATCH.read_text(encoding="utf-8"))).encode("utf-8")
    if sha256(content).hexdigest() != PATCH_SHA:
        raise RuntimeError("Marketplace patch digest changed")
    patch = scratch / "marketplace-input.patch"
    with patch.open("xb") as stream:
        stream.write(content)
    subprocess.run(["git", "apply", "--check", "--whitespace=error-all", str(patch)], cwd=trial, check=True)
    subprocess.run(["git", "apply", "--whitespace=error-all", str(patch)], cwd=trial, check=True)
    cpp = trial / "desktop/SZChat/tests/QtDeviceChats.cpp"
    source = cpp.read_text(encoding="utf-8")
    source = replace_once(source, "#include <QStandardPaths>", """#include <QStandardPaths>
#include <QSplitter>
#include <QTemporaryDir>""")
    source = replace_once(source, "int checkMarketplace() {",
                          (HERE / "windows-guard.inc").read_text(encoding="utf-8") + "\nint checkMarketplace() {")
    source = replace_once(source, "\tif (!preferences.isValid()) return 2;",
                          """\tif (!preferences.isValid() || !underTrialProfile(preferences.path())) return 2;""")
    source = replace_once(source, "\tQSettings::setPath(QSettings::IniFormat, QSettings::UserScope, preferences.path());",
                          """\tQSettings::setPath(QSettings::IniFormat, QSettings::UserScope, preferences.path());
	QSettings::setPath(QSettings::IniFormat, QSettings::SystemScope, preferences.path());
	QSettings().setValue("alerts/sound", false);
	QSettings().setValue("alerts/calls", false);
	QSettings().setValue("alerts/badge", false);""")
    source = replace_once(source, '\t\tif (!tabs || !page || tab(*tabs) != -1 || page->isVisible()) return fail("default off");',
                          """\t\tif (!tabs || !page || tab(*tabs) != -1 || page->isVisible()) return fail("default off");
		const auto sizesBefore = marketplaceSearch(window);
		if (sizesBefore.first <= 0 || sizesBefore.second <= sizesBefore.first) return fail("search before install");""")
    source = replace_once(source, '\t\tif (page->isVisible() || !list->isVisible()) return fail("switch back to Chats");',
                          """\t\tif (page->isVisible() || !list->isVisible()) return fail("switch back to Chats");
		const auto sizesAfter = marketplaceSearch(window);
		if (qAbs(sizesBefore.first - sizesAfter.first) > 4 || qAbs(sizesBefore.second - sizesAfter.second) > 4) {
			return fail("search width after tab switch");
		}""")
    entry = "int main(int argc, char **argv) {"
    if source.count(entry) != 1:
        raise RuntimeError("Unexpected Qt entry point")
    source = source[:source.index(entry)] + (HERE / "windows-main.inc").read_text(encoding="utf-8")
    cpp.write_text(source, encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
