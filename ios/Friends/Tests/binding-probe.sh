#!/bin/bash
# Dedicated test simulator only. This app has a separate bundle ID, keychain and data directory.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${1:?Supply the UDID of a dedicated booted ARM64 test simulator}"
udid=$1
bundle=app.shenzhen.messenger.bindingprobe
dir=$(mktemp -d)
trap 'python3 -c "import shutil,sys;shutil.rmtree(sys.argv[1])" "$dir"' EXIT
LOCAL_ONLY=1 RUST_TARGET=aarch64-apple-ios-sim ./bridge.sh
python3 prepare.py
cp -R Generated Sources "$dir/"
cp -R UITests "$dir/"
cp Tests/BindingProbe.swift "$dir/Sources/"
ln -s "$PWD/Bridge" "$dir/Bridge"
sed 's/^@main$//' Sources/Messenger.swift >"$dir/Sources/Messenger.swift"
sed "s/app.shenzhen.messenger/$bundle/" project.yml >"$dir/project.yml"
sed "s/app.shenzhen.messenger/$bundle/" Simulator.entitlements >"$dir/Simulator.entitlements"
cd "$dir"
xcodegen generate
xcodebuild -quiet -project SZMessenger.xcodeproj -scheme SZMessenger -configuration Debug -derivedDataPath DerivedData \
  -destination 'generic/platform=iOS Simulator' ARCHS=arm64 CODE_SIGNING_ALLOWED=NO \
  'SWIFT_ACTIVE_COMPILATION_CONDITIONS=$(inherited) LOCAL_ONLY' build
xcrun simctl install "$udid" DerivedData/Build/Products/Debug-iphonesimulator/SZMessenger.app
result="$(xcrun simctl get_app_container "$udid" "$bundle" data)/tmp/probe-result"
if [[ -f "$result" ]]; then unlink "$result"; fi
xcrun simctl launch --terminate-running-process "$udid" "$bundle" -noDiscovery
for _ in {1..200}; do
    if [[ -f "$result" ]]; then break; fi
    sleep 0.1
done
status="Probe timed out"
if [[ -f "$result" ]]; then status=$(cat "$result"); fi
xcrun simctl uninstall "$udid" "$bundle"
echo "Native iOS helper call_poll, groups and Nearby snapshots and unsubscribe: $status"
[[ "$status" == PASS ]]
