#!/bin/bash
# Unsigned development builds only. Keep the full Telegram Bazel target untouched.
set -euo pipefail
cd "$(dirname "$0")"
case "${1:-simulator}" in
    simulator) destination='generic/platform=iOS Simulator'; export RUST_TARGET=aarch64-apple-ios-sim ;;
    device) destination='generic/platform=iOS'; export RUST_TARGET=aarch64-apple-ios ;;
    *) echo "Usage: ./build.sh [simulator|device]" >&2; exit 2 ;;
esac
./bridge.sh
python3 prepare.py
broadcast=0
if [[ "${1:-simulator}" == device ]]; then broadcast=1; fi
python3 -B configure.py "${SZCHAT_BROADCAST:-$broadcast}" "${SZCHAT_PUSH:-0}"
conditions='$(inherited)'
if [[ "${LOCAL_ONLY:-0}" == 1 ]]; then conditions="$conditions LOCAL_ONLY"; fi
xcodebuild -project SZMessenger.xcodeproj -scheme SZMessenger -configuration Debug -derivedDataPath DerivedData \
    -destination "$destination" ARCHS=arm64 CODE_SIGNING_ALLOWED=NO "SWIFT_ACTIVE_COMPILATION_CONDITIONS=$conditions" build
