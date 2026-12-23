#!/bin/sh
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
SDK=${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/Library/Android/sdk}}
PLATFORM=${ANDROID_PLATFORM:-android-36}
TOOLS=${ANDROID_BUILD_TOOLS:-36.0.0}
JAR="$SDK/platforms/$PLATFORM/android.jar"
BT="$SDK/build-tools/$TOOLS"
[ -f "$JAR" ] || { echo "Missing Android platform: $JAR" >&2; exit 2; }
[ -x "$BT/aapt" ] && [ -x "$BT/d8" ] && [ -x "$BT/apksigner" ] || { echo "Missing build-tools $TOOLS under $SDK" >&2; exit 2; }
rm -rf "$ROOT/out/classes" "$ROOT/out/dex" "$ROOT/out/probe-unsigned.apk" "$ROOT/out/probe-aligned.apk" "$ROOT/out/probe.apk"
mkdir -p "$ROOT/out/classes" "$ROOT/out/dex"
javac -source 8 -target 8 -Xlint:-options -cp "$JAR" -d "$ROOT/out/classes" "$ROOT/src/probe/ProbeActivity.java"
"$BT/d8" --lib "$JAR" --min-api 31 --output "$ROOT/out/dex" "$ROOT/out/classes/probe/"*.class
"$BT/aapt" package -f -M "$ROOT/AndroidManifest.xml" -I "$JAR" -F "$ROOT/out/probe-unsigned.apk"
(cd "$ROOT/out/dex" && "$BT/aapt" add "$ROOT/out/probe-unsigned.apk" classes.dex)
"$BT/zipalign" -f 4 "$ROOT/out/probe-unsigned.apk" "$ROOT/out/probe-aligned.apk"
KEY="$ROOT/out/probe-debug.keystore"
if [ ! -f "$KEY" ]; then
  keytool -genkeypair -keystore "$KEY" -storepass android -keypass android -alias probe -dname "CN=Disposable Emulator Probe" -keyalg RSA -keysize 2048 -validity 3650 >/dev/null 2>&1
fi
"$BT/apksigner" sign --ks "$KEY" --ks-pass pass:android --key-pass pass:android --out "$ROOT/out/probe.apk" "$ROOT/out/probe-aligned.apk"
echo "$ROOT/out/probe.apk"
