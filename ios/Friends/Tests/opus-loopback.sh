#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
: "${1:?Supply the UDID of a booted ARM64 test simulator}"
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
xcrun --sdk iphonesimulator clang -target arm64-apple-ios17.0-simulator \
    -isysroot "$(xcrun --sdk iphonesimulator --show-sdk-path)" \
    Tests/opus-loopback.c Bridge/target/aarch64-apple-ios-sim/debug/libszfriends_ios.a \
    -o "$dir/opus-loopback"
xcrun simctl spawn "$1" "$dir/opus-loopback"
