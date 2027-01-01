"""Add only the private Qt test target to an already-reviewed disposable checkout."""

import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys


HERE = Path(__file__).resolve().parent
BASE = "a81480a6141415deccc395df08969eb86a11dd9f"
CORE = Path("stack/apps/pdf/portable/friends/core-rs")
LINUX = Path("desktop/SZChat/Linux.cmake")
MANIFEST_SHA = "124c44348641982ba5bc16e5742bb019b17d0655202f446a94cde468165dbcff"
FIXTURE_SOURCE_SHA = "fb2594ea5eb1bbcbec82a9cdf27a7c1d2d891bc2e65561d625508b4763a5100f"
SEND = "QString FriendsClient::send(const QString &type, QJsonObject fields) {"


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def source_git(source, *command):
    return subprocess.check_output(["git", "--no-optional-locks", *command], cwd=source)


def projection(root):
    paths = sorted(
        file.relative_to(root).as_posix()
        for branch in ("crates", "vendor")
        for file in (root / branch).rglob("*")
        if file.is_file() and not {"tests", "benches", "examples"}.intersection(file.relative_to(root).parts)
    )
    lines = "".join(f"{digest((root / path).read_bytes())}  {path}\n" for path in paths)
    return digest(lines.encode())


def stage(source, commit, build):
    temp = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True)
    require(source.is_relative_to(temp) and source != temp and temp != Path("/"),
            "Only a disposable checkout below RUNNER_TEMP is accepted.")
    require(re.fullmatch(r"[0-9a-f]{40}", commit) and build > 99, "Invalid candidate build pin.")
    require(source_git(source, "rev-parse", "HEAD").decode().strip() == commit, "Source commit mismatch.")
    require(not source_git(source, "status", "--porcelain"), "The trial checkout must start clean.")
    manifest = (HERE / "release-overlay.json").read_bytes()
    require(digest(manifest) == MANIFEST_SHA, "The reviewed source manifest changed.")
    review = json.loads(manifest)
    wanted = {LINUX.as_posix()}
    for item in review["qt"] + review["core"]:
        path = item["path"]
        expected = item.get("result_sha256") or item["reference_sha256"]
        require(digest((source / path).read_bytes()) == expected, "Candidate source digest mismatch.")
        wanted.add(path)
    paths = set(source_git(source, "diff", "--name-only", BASE, commit).decode().splitlines())
    require(paths == wanted, "Candidate has paths outside the reviewed overlay.")
    old_linux = source_git(source, "show", f"{BASE}:{LINUX.as_posix()}")
    before = b"set(SZCHAT_BUILD 99)"
    after = f"set(SZCHAT_BUILD {build})".encode()
    require(old_linux.count(before) == 1 and (source / LINUX).read_bytes() == old_linux.replace(before, after),
            "Linux.cmake changed outside the independent build counter.")
    require(projection(source / CORE) == review["core_projection"]["reviewed_target_sha256"],
            "Candidate core projection mismatch.")
    desktop = source / "desktop/SZChat"
    fixture_source = HERE / "CancelTrial.cpp"
    require(digest(fixture_source.read_bytes()) == FIXTURE_SOURCE_SHA, "The reviewed Qt fixture source changed.")
    fixture = desktop / "tests/LinuxTrial"
    fixture.mkdir(mode=0o700)
    shutil.copyfile(fixture_source, fixture / "CancelTrial.cpp")
    client = (desktop / "FriendsClient.cpp").read_text()
    require(client.count(SEND) == 1, "The request adapter anchor changed.")
    (fixture / "FriendsClient.cpp").write_text(client.replace(SEND, SEND + """
    extern QString captureLinuxTrialRequest(const QString &, const QJsonObject &);
    return captureLinuxTrialRequest(type, fields);
""", 1))
    with (desktop / "CMakeLists.txt").open("a") as cmake:
        cmake.write("""
if(NOT CMAKE_SYSTEM_NAME STREQUAL "Linux" OR SZCHAT_LOCAL_ONLY)
    message(FATAL_ERROR "Linux Cancel trial requires Linux production Qt objects")
endif()
add_executable(SZChatLinuxCancelTrial EXCLUDE_FROM_ALL
    tests/LinuxTrial/CancelTrial.cpp tests/LinuxTrial/FriendsClient.cpp)
target_include_directories(SZChatLinuxCancelTrial PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}")
szchat_link(SZChatLinuxCancelTrial)
""")
    print("Exact Linux candidate source and core projection verified for the private Qt fixture.")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("Usage: stage-fixture.py DISPOSABLE-CHECKOUT EXACT-COMMIT LINUX-BUILD")
    stage(Path(sys.argv[1]).resolve(strict=True), sys.argv[2], int(sys.argv[3]))
