#!/bin/sh
set -eu
umask 077
cd "$(dirname "$0")"
SDK=${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/Library/Android/sdk}}
JAR="$SDK/platforms/android-36/android.jar"
BT="$SDK/build-tools/36.0.0"
mkdir -p out
key=out/emulator.keystore
if [ ! -f "$key" ]; then
  keytool -genkeypair -keystore "$key" -storepass android -keypass android -alias source \
    -dname "CN=SZ Chat isolated emulator" -keyalg RSA -keysize 2048 -validity 3650 >/dev/null 2>&1
fi
build() {
  name=$1; manifest=$2; source=$3; classes=$4; shift 4
  dir="out/$name"
  rm -rf "$dir"
  mkdir -p "$dir/classes" "$dir/dex"
  javac -source 8 -target 8 -Xlint:-options -cp "$JAR" -d "$dir/classes" "$source"/*.java
  "$BT/d8" --lib "$JAR" --min-api 31 --output "$dir/dex" "$dir/classes/$classes/"*.class
  "$BT/aapt" package -f -M "$manifest" -I "$JAR" -F "$dir/app.apk" "$@"
  (cd "$dir/dex" && "$BT/aapt" add ../app.apk classes.dex)
  "$BT/zipalign" -f 4 "$dir/app.apk" "$dir/aligned.apk"
  "$BT/apksigner" sign --ks "$key" --ks-pass pass:android --out "out/$name.apk" "$dir/aligned.apk"
  "$BT/apksigner" verify "out/$name.apk"
  echo "out/$name.apk"
}
build source AndroidManifest.xml src app/shenzhen/source -S res
if [ "${1:-}" = "--fixtures" ]; then
  build fixture fixture/AndroidManifest.xml fixture test/szchat/synthetic
  build unselected fixture/AndroidManifest.xml fixture test/szchat/synthetic --rename-manifest-package test.szchat.other
fi
