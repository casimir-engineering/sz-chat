#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
python3 .agents/skills/process-inbox/scripts/workspace.py build-wait
xcrun swiftc -target "$(uname -m)-apple-macosx14.0" -swift-version 5 -parse-as-library -O \
  ../ios/Friends/Sources/{VideoFrames,VideoCodec,VideoTuning}.swift \
  SZChat/tests/BluetoothVideo.swift -o "$stage/bluetooth-video"
"$stage/bluetooth-video"
