#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
[[ "${1:-}" == /* ]] || { echo "Usage: QtDeviceBuild.sh /absolute/test-directory" >&2; exit 2; }
umask 077
out="$1"
mkdir -p "$out"
moc="$(pkg-config --variable=libexecdir Qt6Core)/moc"
[[ -x "$moc" ]] || moc="$(command -v moc6 || command -v moc)"
sources=()
for name in FriendsClient ChatCallEngine ChatMedia; do
  python3 .agents/skills/process-inbox/scripts/workspace.py build-wait
  "$moc" -f"$PWD/SZChat/$name.h" "SZChat/$name.h" -o "$out/moc_$name.cpp"
  sources+=("$out/moc_$name.cpp")
done
options=(-DSZCHAT_LOCAL_ONLY)
if [[ "${2:-}" == "--native" ]]; then
  ios=../ios/Friends/Sources
  swiftdir="$(dirname "$(xcrun --find swiftc)")/../lib/swift/macosx"
  python3 .agents/skills/process-inbox/scripts/workspace.py build-wait
  xcrun swiftc -swift-version 5 -O -whole-module-optimization -parse-as-library -emit-library -static \
    "$ios"/{VideoFrames,VideoTuning,VideoCodec}.swift SZChat/tests/device/NativeVideo.swift -o "$out/libQA.a"
  options+=(-DSZCHAT_NATIVE_PROBE "$out/libQA.a" "-L$swiftdir" "-L$(xcrun --show-sdk-path)/usr/lib/swift")
fi
python3 .agents/skills/process-inbox/scripts/workspace.py build-wait
"${CXX:-c++}" -g -std=c++20 -Wall -Wextra -Werror "${options[@]}" \
  SZChat/tests/QtDeviceCall.cpp SZChat/ChatCallEngine.cpp SZChat/FriendsClient.cpp \
  "${sources[@]}" $(pkg-config --cflags --libs Qt6Core Qt6Gui Qt6Network) -o "$out/QtDeviceCall"
if [[ "${2:-}" == "--self-test" ]]; then
  python3 .agents/skills/process-inbox/scripts/workspace.py build-wait
  "${CXX:-c++}" -g -std=c++20 -Wall -Wextra -Werror \
    SZChat/tests/QtDeviceLifecycle.cpp SZChat/ChatCallEngine.cpp \
    "${sources[@]}" $(pkg-config --cflags --libs Qt6Core Qt6Gui) -o "$out/QtDeviceLifecycle"
  "$out/QtDeviceLifecycle"
fi
