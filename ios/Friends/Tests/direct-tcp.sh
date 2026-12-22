#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
: "${1:?Supply the UDID of a dedicated booted ARM64 test simulator}"
dir=$(mktemp -d)
trap 'python3 -c "import shutil,sys;shutil.rmtree(sys.argv[1])" "$dir"' EXIT
xcrun --sdk iphonesimulator swiftc -sdk "$(xcrun --sdk iphonesimulator --show-sdk-path)" \
    -target arm64-apple-ios17.0-simulator Generated/NetworkDiscovery.swift Tests/DirectTCP.swift -o "$dir/tcp"
xcrun simctl spawn "$1" "$dir/tcp"
