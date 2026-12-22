#!/bin/bash
# Only for an empty disposable simulator. This installs the app and creates a local identity.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${1:?Supply the UDID of a booted disposable iOS simulator}"
xcrun simctl list devices booted -j | python3 -c '
import json, sys
devices = json.load(sys.stdin)["devices"]
if not any(d["udid"] == sys.argv[1] for runtime, items in devices.items()
           if ".iOS-" in runtime for d in items):
    sys.exit("Expected a booted iOS simulator")
' "$1"
./build.sh
xcodebuild -quiet -project SZMessenger.xcodeproj -scheme SZMessenger \
  -destination "platform=iOS Simulator,id=$1" -parallel-testing-enabled NO \
  -collect-test-diagnostics never -derivedDataPath DerivedData -configuration Debug test
