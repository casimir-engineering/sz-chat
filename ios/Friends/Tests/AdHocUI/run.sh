#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"

out=$(mktemp -d /tmp/sz-adhoc-ui.XXXXXX)
simulator=""
recorder=""
finish_recording() {
  if [[ -n "$recorder" ]]; then
    kill -INT "$recorder" 2>/dev/null || true
    wait "$recorder" 2>/dev/null || true
    recorder=""
  fi
}
cleanup() {
  finish_recording
  if [[ -n "$simulator" ]]; then
    xcrun simctl shutdown "$simulator" >/dev/null 2>&1 || true
    xcrun simctl delete "$simulator" >/dev/null 2>&1 || true
  fi
}
trap cleanup EXIT

xcodegen generate --spec Project.yml
read -r runtime device_type < <(python3 - <<'PY'
import json
import subprocess

runtimes = json.loads(subprocess.check_output(["xcrun", "simctl", "list", "runtimes", "-j"]))["runtimes"]
devices = json.loads(subprocess.check_output(["xcrun", "simctl", "list", "devicetypes", "-j"]))["devicetypes"]
runtime = next((r["identifier"] for r in runtimes if r.get("version") == "26.5" and r.get("isAvailable")), None)
device = next((d["identifier"] for d in devices if d.get("name") == "iPhone 17"), None)
if not runtime or not device:
    raise SystemExit("iOS 26.5 and iPhone 17 simulator runtimes are required")
print(runtime, device)
PY
)
simulator=$(xcrun simctl create "SZ AdHoc UI Fixture $(date +%s)" "$device_type" "$runtime")
xcrun simctl boot "$simulator"
xcrun simctl bootstatus "$simulator" -b

xcrun simctl io "$simulator" recordVideo --codec=h264 --force "$out/update-flow.mp4" >"$out/recording.log" 2>&1 &
recorder=$!
for _ in $(seq 1 100); do
  if rg -q "Recording started" "$out/recording.log"; then break; fi
  sleep 0.1
done
if ! rg -q "Recording started" "$out/recording.log"; then
  cat "$out/recording.log" >&2
  exit 1
fi

set +e
xcodebuild test \
  -project SZAdHocFixture.xcodeproj \
  -scheme SZAdHocFixture \
  -destination "platform=iOS Simulator,id=$simulator" \
  -derivedDataPath "$out/DerivedData" \
  -resultBundlePath "$out/TestResults.xcresult" \
  -parallel-testing-enabled NO \
  -collect-test-diagnostics never >"$out/xcodebuild.log" 2>&1
result=$?
set -e
finish_recording

duration=$(ffprobe -v error -show_entries format=duration -of default=noprint_wrappers=1:nokey=1 "$out/update-flow.mp4")
python3 ../../../tools/animation_sheet.py "$out/update-flow.mp4" "$out/frames" \
  --start 0 --end "$duration" --tile-width 220 --columns 6 --rows 4
if [[ $result -ne 0 ]]; then
  tail -120 "$out/xcodebuild.log" >&2
  exit "$result"
fi
echo "Test and frame review files: $out"
