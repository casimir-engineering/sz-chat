#!/bin/sh
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
APK="$ROOT/out/probe.apk"
if [ ! -f "$APK" ]; then "$ROOT/build.sh" >/dev/null; fi
if [ "$#" -ne 3 ]; then echo "Usage: $0 SZCHAT_HOST_SERIAL SENDER_SERIAL RECEIVER_SERIAL" >&2; exit 2; fi
HOST=$1 SENDER=$2 RECEIVER=$3
ADB=${ADB:-${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/Library/Android/sdk}}/platform-tools/adb}
APP=probe.bitchat/probe.ProbeActivity
[ "$HOST" != "$SENDER" ] && [ "$HOST" != "$RECEIVER" ] && [ "$SENDER" != "$RECEIVER" ] || { echo "Host, sender and receiver must be three distinct emulator serials" >&2; exit 2; }
for serial in "$HOST" "$SENDER" "$RECEIVER"; do
  "$ADB" -s "$serial" get-state 2>/dev/null | grep -qx device || { echo "Emulator $serial is not online" >&2; exit 2; }
  qemu=$("$ADB" -s "$serial" shell getprop ro.kernel.qemu | tr -d '\r')
  hardware=$("$ADB" -s "$serial" shell getprop ro.hardware | tr -d '\r')
  [ "$qemu" = 1 ] && { [ "$hardware" = ranchu ] || [ "$hardware" = goldfish ]; } || {
    echo "Refusing non-ranchu/goldfish emulator $serial (qemu=$qemu hardware=$hardware)" >&2; exit 2;
  }
done
wait_for() {
  serial=$1 pattern=$2 seconds=$3
  i=0
  while [ "$i" -lt "$seconds" ]; do
    if "$ADB" -s "$serial" logcat -d -s MeshProbe:I '*:S' 2>/dev/null | grep -F "run=$RUN_ID $pattern" >/dev/null; then return 0; fi
    sleep 1
    i=$((i + 1))
  done
  "$ADB" -s "$serial" logcat -d -s MeshProbe:I '*:S' 2>/dev/null | grep -F "run=$RUN_ID " >&2 || true
  echo "Timed out waiting for $pattern on $serial (host: $HOST)" >&2
  exit 1
}
RUN_ID="$(date +%s)-$$"
for serial in "$SENDER" "$RECEIVER"; do
  "$ADB" -s "$serial" shell am force-stop probe.bitchat >/dev/null 2>&1 || true
  "$ADB" -s "$serial" install -r "$APK" >/dev/null
  "$ADB" -s "$serial" shell pm grant probe.bitchat android.permission.BLUETOOTH_SCAN
  "$ADB" -s "$serial" shell pm grant probe.bitchat android.permission.BLUETOOTH_CONNECT
done
"$ADB" -s "$RECEIVER" shell am start -n "$APP" --es mode receiver --es run "$RUN_ID" >/dev/null
wait_for "$RECEIVER" "READY mode=receiver" 45
"$ADB" -s "$SENDER" shell am start -n "$APP" --es mode sender --es run "$RUN_ID" >/dev/null
wait_for "$SENDER" "SENT_FRESH_ENCRYPTED:" 60
wait_for "$RECEIVER" "RECEIVED:" 15
sleep 2
SENDER_LOG=$("$ADB" -s "$SENDER" logcat -d -s MeshProbe:I '*:S' | grep -F "run=$RUN_ID ")
RECEIVER_LOG=$("$ADB" -s "$RECEIVER" logcat -d -s MeshProbe:I '*:S' | grep -F "run=$RUN_ID ")
SENT=$(printf '%s\n' "$SENDER_LOG" | sed -n 's/^.*SENT_ENCRYPTED:\([^ ]*\).*$/\1/p')
FRESH=$(printf '%s\n' "$SENDER_LOG" | sed -n 's/^.*SENT_FRESH_ENCRYPTED:\([^ ]*\).*$/\1/p')
PUBLIC=$(printf '%s\n' "$SENDER_LOG" | sed -n 's/^.*SENT_PUBLIC:\([^ ]*\).*$/\1/p')
REPLAY=$(printf '%s\n' "$SENDER_LOG" | sed -n 's/^.*SENT_REPLAY:\([^ ]*\).*$/\1/p')
RECEIVED=$(printf '%s\n' "$RECEIVER_LOG" | sed -n 's/^.*RECEIVED:\([^ ]*\).*$/\1/p')
[ -n "$SENT" ] && [ -n "$FRESH" ] && [ -n "$PUBLIC" ] && [ -n "$REPLAY" ] || { echo "Missing a sender control packet" >&2; printf '%s\n' "$SENDER_LOG" >&2; exit 1; }
COUNT=$(printf '%s\n' "$RECEIVED" | sed '/^$/d' | wc -l | tr -d ' ')
[ "$COUNT" = 2 ] || { echo "Expected exactly two forwarded encrypted packets (original + fresh control), saw $COUNT" >&2; printf '%s\n' "$RECEIVER_LOG" >&2; exit 1; }
python3 -I - "$SENT" "$FRESH" "$PUBLIC" "$REPLAY" "$RECEIVED" <<'PY'
import base64, sys
sent, fresh, public, replay = (bytearray(base64.b64decode(value, validate=True)) for value in sys.argv[1:5])
received = [bytearray(base64.b64decode(value, validate=True)) for value in sys.argv[5].splitlines() if value]
assert len(received) == 2, f"expected two observations, got {len(received)}"
assert sent[1] == fresh[1] == 0x11, "sender controls are not encrypted Noise packets"
assert sent[2] == fresh[2] == 3, "sender controls must start at TTL 3"
assert sent == replay, "duplicate replay must be byte-identical to the first packet"
assert sent != fresh, "fresh control packet must differ from the replay"
assert public[0] == 1 and public[1] == 0x02 and public[11] == 2, "public control is not a signed, unaddressed v1 chat packet"
public_len = int.from_bytes(public[12:14], "big")
assert public[22:22 + public_len] == b"public relay probe", "public control payload is not the synthetic public text"
assert len(public) == 256, f"unexpected public test frame size: {len(public)}"
expected = []
for packet in (sent, fresh):
    forwarded = packet.copy()
    forwarded[2] = 2
    expected.append(forwarded)
assert sorted(map(bytes, received)) == sorted(map(bytes, expected)), "forwarded bytes differ from sender frames except for TTL"
print("PASS. Both synthetic 0x11 packets arrived unchanged except TTL 3 → 2. Public 0x02 and the replay were suppressed.")
PY
