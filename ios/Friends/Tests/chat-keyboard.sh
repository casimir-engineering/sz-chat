#!/bin/bash
# Build a separate SwiftUI fixture without changing or building the production checkout.
set -euo pipefail
source_root=$(cd "$(dirname "$0")/.." && pwd)

case "${1:-}" in
    prepare)
        work=$(mktemp -d "${TMPDIR:-/tmp}/sz-chat-keyboard.XXXXXX")
        printf '%s\n' "$work"
        archive="$source_root/Bridge/target/aarch64-apple-ios-sim/debug/libszfriends_ios.a"
        test -f "$archive"
        cp -R "$source_root/Sources" "$source_root/Generated" "$work/"
        cp "$source_root/Simulator.entitlements" "$source_root/project.yml" "$work/"
        mkdir -p "$work/UITests" "$work/Bridge/target/aarch64-apple-ios-sim/debug"
        ln -s "$archive" "$work/Bridge/target/aarch64-apple-ios-sim/debug/libszfriends_ios.a"
        cp "$source_root/Tests/ChatKeyboardFixture.swift" "$source_root/Tests/ScanFixture.swift" "$work/Sources/"
        cp "$source_root/Tests/ChatKeyboardUITests.swift" "$work/UITests/"
        cd "$work"
        python3 - <<'PY'
from pathlib import Path
import plistlib

entry = Path('Sources/Messenger.swift')
source = entry.read_text()
assert source.count('@main\nstruct Messenger') == 1
entry.write_text(source.replace('@main\nstruct Messenger', 'struct Messenger'))

bridge = Path('Sources/Friends.swift')
source = bridge.read_text()
start = source.index('    private init() {')
end = source.index('\n    private func loadLocal(', start)
source = source[:start] + '    private init() { ready = true; supportsGroups = true; supportsGroupSearch = true; supportsMesh = true; device = "fixture"; vault = try? LocalVault(device: device); ChatKeyboardFixture.configure(self) }\n' + source[end:]
start = source.index('    private func write(_ frame: JSON) {')
end = source.index('\n    func call(', start)
source = source[:start] + '''    private func write(_ frame: JSON) {
        DispatchQueue.main.async { ChatKeyboardFixture.submit(frame, to: self) }
    }
''' + source[end:]
bridge.write_text(source)
# Use a new test-only iOS pasteboard and assert the exact bytes after every user action.
scan = Path('Sources/ImageScan.swift')
source = scan.read_text()
assert source.count("UIPasteboard.general.setItems(") == 1
scan.write_text(source.replace("UIPasteboard.general.setItems(", "ScanFixture.setItems("))
# The disposable UI harness never contacts OpenRouter, even if it accidentally gets a real key.
network = Path("Sources/AssistantNetwork.swift")
network.write_text('''import Foundation
enum AssistantNetwork {
    enum Failure: Error {
        case offline
        var text: String { "Fixture unavailable" }
    }
    static func send(body: JSON, key: String) async throws -> String {
        guard key == "local-test-only", body.text("transport") == "fixture" else { throw Failure.offline }
        try await Task.sleep(for:.seconds(1))
        return "fixture-plan"
    }
}
''')

project = Path('project.yml')
source = project.read_text()
assert 'PRODUCT_BUNDLE_IDENTIFIER: app.shenzhen.messenger\n' in source
project.write_text(source.replace('SZChatUITests', 'SZChatKeyboardUITests')
                   .replace('PRODUCT_BUNDLE_IDENTIFIER: app.shenzhen.messenger',
                            'PRODUCT_BUNDLE_IDENTIFIER: app.shenzhen.messenger.keyboard-fixture')
                   .replace('CFBundleDisplayName: SZ Chat', 'CFBundleDisplayName: SZ Chat Keyboard Fixture'))

entitlements = Path('Simulator.entitlements')
data = plistlib.loads(entitlements.read_bytes())
assert data['application-identifier'] == 'app.shenzhen.messenger'
data['application-identifier'] = 'app.shenzhen.messenger.keyboard-fixture'
entitlements.write_bytes(plistlib.dumps(data))
PY
        xcodegen generate >> "$work/build.log" 2>&1
        xcodebuild -project SZMessenger.xcodeproj -scheme SZMessenger -configuration Debug \
            -derivedDataPath "$work/DerivedData" -destination 'generic/platform=iOS Simulator' \
            ARCHS=arm64 CODE_SIGNING_ALLOWED=NO build-for-testing >> "$work/build.log" 2>&1
        ;;
    run|run-group|run-routes|run-assistant|run-folders|run-access|run-updater|run-plugins|run-scan|run-empty)
        check=testKeyboardRemainsVisibleAfterSending
        if [[ "$1" == run-group ]]; then check=testGroupSearchAcrossPages; fi
        if [[ "$1" == run-folders ]]; then check=testManualChatFolder; fi
        if [[ "$1" == run-scan ]]; then check=testPrivateImageScan; fi
        if [[ "$1" == run-empty ]]; then check=testImageWithoutText; fi
        if [[ "$1" == run-plugins ]]; then check=testLinkedAppRooms; fi
        if [[ "$1" == run-updater ]]; then check=testUpdateSettings; fi
        if [[ "$1" == run-access ]]; then check=testAgentAccessAndDeletion; fi
        if [[ "$1" == run-assistant ]]; then check=testAssistantReviewAndUndo; fi
        if [[ "$1" == run-routes ]]; then check=testForwardedGroupRoutes; fi
        work=${2:?Pass the fixture directory printed by prepare}
        simulator=${3:?Pass the UUID of a booted disposable iOS simulator}
        python3 - "$work" <<'PY'
from pathlib import Path
import plistlib
import sys

root = Path(sys.argv[1])
expected = 'app.shenzhen.messenger.keyboard-fixture'
app = root / 'DerivedData/Build/Products/Debug-iphonesimulator/SZMessenger.app/Info.plist'
assert plistlib.loads(app.read_bytes())['CFBundleIdentifier'] == expected, 'Expected the fixture build'
assert plistlib.loads((root / 'Simulator.entitlements').read_bytes())['application-identifier'] == expected
PY
        xcrun simctl list devices booted -j | python3 -c '
import json, sys, uuid
try:
    wanted = str(uuid.UUID(sys.argv[1])).upper()
except ValueError:
    raise SystemExit("Pass an iOS simulator UUID.")
matches = [device for runtime, devices in json.load(sys.stdin)["devices"].items()
           if runtime.startswith("com.apple.CoreSimulator.SimRuntime.iOS-") for device in devices
           if device["udid"].upper() == wanted and device["state"] == "Booted" and device.get("isAvailable", True)]
raise SystemExit(0 if len(matches) == 1 else "The supplied disposable iOS simulator must be booted.")
' "$simulator"
        xctestrun=$(find "$work/DerivedData/Build/Products" -maxdepth 1 -name '*.xctestrun' -print -quit)
        test -f "$xctestrun"
        evidence=$(mktemp -d "$work/evidence.XXXXXX")
        printf '%s\n' "$evidence"
        xcrun simctl io "$simulator" recordVideo --codec=h264 --force "$evidence/keyboard.mp4" > "$evidence/record.log" 2>&1 &
        recorder=$!
        stop_recording() { kill -INT "$recorder" 2>/dev/null || true; wait "$recorder" || true; }
        trap stop_recording EXIT
        for (( attempt=0; attempt<50; attempt++ )); do
            if grep -q 'Recording started' "$evidence/record.log"; then break; fi
            sleep 0.1
        done
        grep -q 'Recording started' "$evidence/record.log"
        xcodebuild test-without-building -xctestrun "$xctestrun" -destination "platform=iOS Simulator,id=$simulator" \
            -parallel-testing-enabled NO -collect-test-diagnostics never -resultBundlePath "$evidence/test.xcresult" \
            -only-testing:SZChatKeyboardUITests/ChatKeyboardUITests/"$check" \
            > "$evidence/test.log" 2>&1
        ;;
    *) echo "Usage: $0 prepare | run|run-group|run-routes|run-assistant|run-folders|run-access|run-updater|run-plugins|run-scan|run-empty FIXTURE_DIRECTORY BOOTED_SIM_UUID" >&2; exit 2 ;;
esac
