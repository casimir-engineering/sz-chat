#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../../.."
export JAVA_HOME=${JAVA_HOME:-/opt/homebrew/opt/openjdk@17}
sdk=${ANDROID_HOME:-$HOME/Library/Android/sdk}
export PATH="$JAVA_HOME/bin:$sdk/build-tools/36.0.0:$PATH"
app=../android/TMessagesProj_AppFriends/build/tmp/kotlin-classes/preview
# Kotlin is compile-only here. app_process loads the installed APK's runtime.
gradle="${GRADLE_USER_HOME:-$HOME/.gradle}"
shopt -s nullglob
lib=("$gradle"/caches/modules-2/files-2.1/org.jetbrains.kotlin/kotlin-stdlib/2.2.20/*/kotlin-stdlib-2.2.20.jar
     "$gradle"/wrapper/dists/gradle-*/*/gradle-*/lib/kotlin-stdlib-[0-9]*.jar)
shopt -u nullglob
if [[ ${#lib[@]} == 0 ]]; then
    echo "Build the Android preview with Gradle to cache the Kotlin standard library." >&2
    exit 1
fi
api="$sdk/platforms/android-36/android.jar"
out=out/szchat-device
mkdir -p "$out"
python3 .agents/skills/process-inbox/scripts/workspace.py build-wait
javac --release 8 -cp "$app:$api:${lib[0]}" -d "$out" SZChat/tests/device/PhoneClient.java
python3 .agents/skills/process-inbox/scripts/workspace.py build-wait
d8 --lib "$api" --classpath "${lib[0]}" --classpath "$app" --min-api 29 --output "$out/phone.jar" "$out/PhoneClient.class"
