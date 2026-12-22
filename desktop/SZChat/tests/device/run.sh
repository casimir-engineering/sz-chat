#!/usr/bin/env bash
# Isolated call and messaging checks for macOS + a USB-connected Android test phone.
set -euo pipefail
: "${ANDROID_SERIAL:?Select one physical Android test phone}"
cd "$(dirname "$0")/../../.."
scripts=SZChat/tests
qa="$scripts/device"
bin="$PWD/out/szchat-device/debug"
"$qa/build.sh"
"$qa/phone-client.sh"
SZCHAT_LOCAL_ONLY=1 ./SZChat/build.sh
python3 .agents/skills/process-inbox/scripts/workspace.py build-wait
cmake --build out/szchat-local --parallel 5 --target QtDeviceChats SZChatWindowCalls
out/szchat-local/SZChatWindowCalls
cp out/szchat-local/QtDeviceChats "$bin/"
"$scripts/QtDeviceBuild.sh" "$bin" --self-test
python3 -B "$qa/ringing.py"
python3 "$qa/check.py" --chats
python3 "$qa/check.py"
python3 "$qa/check.py" --tcp
python3 "$qa/check.py" --qt
"$scripts/QtDeviceBuild.sh" "$bin" --native
python3 "$qa/check.py" --qt --native
python3 "$qa/check.py" --qt --native --answer
python3 "$qa/check.py" --qt --native --answer --tcp
