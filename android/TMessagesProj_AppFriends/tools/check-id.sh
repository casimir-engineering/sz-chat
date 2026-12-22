#!/bin/bash
# Synthetic-only, no launcher or instrumentation installation. Build :assemblePreview
# and :assembleDebugAndroidTest first. The test runs against the actual preview APK.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${ANDROID_SERIAL:?Select one Android device}"
export ANDROID_HOME=${ANDROID_HOME:-$HOME/Library/Android/sdk}
export JAVA_HOME=${JAVA_HOME:-/opt/homebrew/opt/openjdk@17}
export PATH="$JAVA_HOME/bin:$ANDROID_HOME/platform-tools:$ANDROID_HOME/build-tools/36.0.0:$PATH"
apk="$PWD/build/outputs/apk/preview/SZMessenger-preview.apk"
tests="$PWD/build/outputs/apk/androidTest/debug/SZMessenger-debug-androidTest.apk"
./verify-preview.sh
scratch=$(mktemp -d)
remote=""
cleanup() {
  if [[ "$remote" =~ ^/data/local/tmp/szchat-id\.[a-zA-Z0-9]{8}$ ]]; then
    adb shell "rm -rf '$remote'"
  fi
  rm -rf "$scratch"
}
trap cleanup EXIT
cd "$scratch"
mkdir -p tessdata
cat > PrintId.java <<'JAVA'
import java.awt.*;
import java.awt.image.BufferedImage;
import java.io.File;
import javax.imageio.ImageIO;

class PrintId {
  public static void main(String[] args) throws Exception {
    BufferedImage image = new BufferedImage(1080,1080,BufferedImage.TYPE_INT_RGB);
    Graphics2D g = image.createGraphics();
    g.setRenderingHint(RenderingHints.KEY_TEXT_ANTIALIASING,RenderingHints.VALUE_TEXT_ANTIALIAS_ON);
    g.setColor(Color.WHITE);
    g.fillRect(0,0,1080,1080);
    g.setFont(new Font(Font.SANS_SERIF,Font.PLAIN,112));
    g.setColor(Color.BLACK);
    g.drawString("cottage-violet",(1080-g.getFontMetrics().stringWidth("cottage-violet"))/2,575);
    g.dispose();
    ImageIO.write(image,"png",new File("test.png"));
  }
}
JAVA
java -Djava.awt.headless=true PrintId.java
unzip -p "$apk" assets/tessdata/eng.traineddata >tessdata/eng.traineddata
unzip -j -q "$apk" 'lib/arm64-v8a/libjpeg.so' 'lib/arm64-v8a/libleptonica.so' \
  'lib/arm64-v8a/libpngx.so' 'lib/arm64-v8a/libtesseract.so'
cp "$apk" app.apk
cp "$tests" test.apk
cat > IdProbe.java <<'JAVA'
import dalvik.system.PathClassLoader;
public final class IdProbe {
  public static void main(String[] args) throws Exception {
    try { probe(args[0]); }
    catch (Throwable error) { error.printStackTrace(); System.exit(1); }
  }
  static void probe(String root) throws Exception {
    PathClassLoader loader = new PathClassLoader(root + "/app.apk:" + root + "/test.apk",
        root, IdProbe.class.getClassLoader());
    Object result = loader.loadClass("org.telegram.friends.FriendsScannerTestKt")
        .getDeclaredMethod("runFriendsScannerTest", String.class).invoke(null, root);
    if (!result.toString().startsWith("PASS")) throw new AssertionError("ID test failed");
    System.out.println(result);
  }
}
JAVA
sdk="$ANDROID_HOME/platforms/android-36/android.jar"
javac --release 8 -cp "$sdk" IdProbe.java
d8 --min-api 29 --lib "$sdk" --output probe.jar IdProbe.class
remote=$(adb shell mktemp -d /data/local/tmp/szchat-id.XXXXXXXX |tr -d '\r')
[[ "$remote" =~ ^/data/local/tmp/szchat-id\.[a-zA-Z0-9]{8}$ ]] || exit 2
adb push test.png app.apk test.apk probe.jar tessdata *.so "$remote/" >/dev/null
adb shell "cd '$remote' && chmod 444 probe.jar app.apk test.apk *.so && CLASSPATH=$remote/probe.jar app_process /system/bin IdProbe $remote"
