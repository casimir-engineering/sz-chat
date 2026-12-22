#!/bin/bash
# Run synthetic codec checks on one Android test device without installing an APK.
# Requires the normal build prerequisites, adb, d8 and FFmpeg with libsvtav1.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${ANDROID_SERIAL:?Select one device with ANDROID_SERIAL}"
export ANDROID_HOME=${ANDROID_HOME:-$HOME/Library/Android/sdk}
export JAVA_HOME=${JAVA_HOME:-/opt/homebrew/opt/openjdk@17}
export PATH="$JAVA_HOME/bin:$ANDROID_HOME/platform-tools:$ANDROID_HOME/build-tools/36.0.0:$PATH"
adb get-state
./build.sh --offline :assembleDebug :assembleDebugAndroidTest
scratch=$(mktemp -d)
remote=""
cleanup() {
  if [[ $remote =~ ^/data/local/tmp/szchat-test\.[a-zA-Z0-9]{8}$ ]]; then
    adb shell "cd $remote && rm -f probe.jar app.apk test.apk sample.obu && cd .. && rmdir $remote"
  fi
  rm -f "$scratch"/{probe.jar,app.apk,test.apk,sample.obu,MediaProbe.java,MediaProbe.class,CodecProbe.class}
  rmdir "$scratch"
}
trap cleanup EXIT
cp build/outputs/apk/debug/SZMessenger-debug.apk "$scratch/app.apk"
cp build/outputs/apk/androidTest/debug/SZMessenger-debug-androidTest.apk "$scratch/test.apk"
jarpath="$ANDROID_HOME/platforms/android-36/android.jar"
javac --release 8 -cp "$jarpath" -d "$scratch" tools/CodecProbe.java
cd "$scratch"
cat > MediaProbe.java <<'EOF'
public class MediaProbe {
    public static void main(String[] args) throws Exception {
        Class.forName("org.telegram.friends.VideoFilterTestKt")
             .getDeclaredMethod("runVideoFilterTest").invoke(null);
        System.out.println("GPU filter passed");
        System.out.println(Class.forName("org.telegram.friends.CodecLoopbackTestKt")
             .getDeclaredMethod("runCodecLoopbackTest").invoke(null));
    }
}
EOF
javac --release 8 MediaProbe.java
d8 --min-api 29 --lib "$jarpath" --output probe.jar *.class
ffmpeg -hide_banner -loglevel error -f lavfi -i 'testsrc2=size=640x360:rate=15' -pix_fmt yuv420p -frames:v 1 -c:v libsvtav1 -preset 10 -f obu sample.obu
remote=$(adb shell mktemp -d /data/local/tmp/szchat-test.XXXXXXXX |tr -d '\r')
[[ $remote =~ ^/data/local/tmp/szchat-test\.[a-zA-Z0-9]{8}$ ]] || exit 2
adb push probe.jar app.apk test.apk sample.obu "$remote/" >/dev/null
adb shell "cd $remote && chmod 444 probe.jar app.apk test.apk && CLASSPATH=$remote/probe.jar app_process /system/bin CodecProbe $remote/sample.obu"
adb shell "cd $remote && CLASSPATH=$remote/probe.jar:$remote/app.apk:$remote/test.apk app_process /system/bin MediaProbe"
