#!/bin/bash
# Uses this project's pinned Gradle wrapper and the actual Friends checkout.
set -euo pipefail
cd "$(dirname "$0")"
friends=$(cd ../../stack/apps/pdf/portable/friends && pwd)
export JAVA_HOME=${JAVA_HOME:-/opt/homebrew/opt/openjdk@17}
export ANDROID_HOME=${ANDROID_HOME:-$HOME/Library/Android/sdk}
so=${FRIENDS_SO:-$friends/../build/friends/android/jniLibs/arm64-v8a/libszfriends_android.so}
# Cargo tracks changed Rust sources and protocol dependencies. A cached .so
# alone is insufficient when Android and desktop are released together.
if [[ -z "${FRIENDS_SO:-}" ]]; then
  (cd "$friends/core-rs" && SZFRIENDS_FEEDBACK=1 SZFRIENDS_TRANSLATE=1 tools/android-so.sh arm64-v8a)
fi
stage="$PWD/build/stage"
mkdir -p "$stage"/{assets/friends-licenses,jniLibs/arm64-v8a}
# Never package stale helper libraries left by an earlier build in the staging directory.
rm -f "$stage/jniLibs/arm64-v8a/"*.so
# Remove assets left by earlier builds of the embedded Friends pages.
python3 - "$stage/assets" <<'PY'
from pathlib import Path
import shutil
import sys

assets = Path(sys.argv[1])
panel = assets / "friends-panel"
if panel.is_dir() and not panel.is_symlink():
    shutil.rmtree(panel)
else:
    panel.unlink(missing_ok=True)
for dependency in ("react", "react-dom", "scheduler"):
    (assets / "friends-licenses" / f"{dependency}-LICENSE.txt").unlink(missing_ok=True)
PY
# No home services, account sharing or guest IPC. App manifest opts into ISOLATED.
sed '/<!-- home-only:begin -->/,/<!-- home-only:end -->/d' "$friends/tauri/android/src/main/AndroidManifest.xml" > "$stage/AndroidManifest.xml"
sed -E '/^    id\("/s/ version "[^"]+"//' "$friends/android/package/build.gradle.kts" > "$stage/friends.gradle.kts"
cp "$so" "$stage/jniLibs/arm64-v8a/"
cp "$friends"/{LICENSE,NOTICE,ACKNOWLEDGEMENTS.txt} "$stage/assets/friends-licenses/"
if [[ -f "$friends/core-rs/BITCHAT-NOTICES.txt" ]]; then
  { printf '\n\n'; cat "$friends/core-rs/BITCHAT-NOTICES.txt"; } >> "$stage/assets/friends-licenses/ACKNOWLEDGEMENTS.txt"
fi
# The shared list ends with the library. What only this app adds follows here.
{ printf '\n\n'; cat src/main/assets/emoji/LICENSE.txt; } >> "$stage/assets/friends-licenses/ACKNOWLEDGEMENTS.txt"
cp "$friends"/../../../3d/licenses/Tauri-plugins-LICENSE-* "$stage/assets/friends-licenses/"
cp ../LICENSE "$stage/assets/Telegram-LICENSE.txt"
cp src/main/cpp/zstd/LICENSE "$stage/assets/zstd-LICENSE.txt"
licenses="$stage/assets/friends-licenses"
CRATE_LICENCES_PACKAGE=szfriends-android PATH="$(rustup run stable rustc --print sysroot)/bin:$PATH" \
  python3 "$friends/core-rs/tools/crate-licences.py" "$friends/core-rs/Cargo.toml" aarch64-linux-android "$licenses/CRATE-NOTICES.txt"
for dir in "$friends"/core-rs/vendor/*; do
  for notice in "$dir"/LICENSE*; do
    if [[ -f "$notice" ]]; then cp "$notice" "$licenses/$(basename "$dir")-$(basename "$notice")"; fi
  done
done
if [[ $# == 0 ]]; then set -- assembleDebug; fi
exec ./gradlew -p "$PWD" -PfriendsStage="$stage" "$@"
