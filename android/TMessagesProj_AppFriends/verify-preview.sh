#!/bin/bash
# Verify the exact artifact given to a tester. No device, accounts or network.
set -euo pipefail
cd "$(dirname "$0")"
export JAVA_HOME=${JAVA_HOME:-/opt/homebrew/opt/openjdk@17}
export ANDROID_HOME=${ANDROID_HOME:-$HOME/Library/Android/sdk}
tools=$ANDROID_HOME/build-tools/36.0.0
apk=build/outputs/apk/preview/SZMessenger-preview.apk
so=${FRIENDS_SO:-../../stack/apps/pdf/portable/build/friends/android/jniLibs/arm64-v8a/libszfriends_android.so}
"$tools/apksigner" verify "$apk"
python3 - "$apk" "$so" "$tools/aapt" <<'PY'
import hashlib, pathlib, re, subprocess, sys, zipfile
apk, library, aapt = sys.argv[1:]
manifest = subprocess.check_output([aapt, "dump", "xmltree", apk, "AndroidManifest.xml"], text=True)
for field in ("allowBackup", "usesCleartextTraffic"):
    assert re.search(r"android:" + field + r".*0x0$", manifest, re.M), field
assert "android:debuggable" not in manifest
config = pathlib.Path("build/generated/source/buildConfig/preview/org/telegram/friends/BuildConfig.java").read_text()
assert "boolean UPDATE_ENABLED = true;" in config and "boolean UPDATE_TEST = false;" in config
assert "TestUpdateHint" not in manifest and ".updatertest" not in manifest
assert "android.permission.BIND_JOB_SERVICE" in manifest and "app.shenzhen.messenger.updates" in manifest
for component in ("CallService", "IncomingCallActivity", "UpdateActivity"):
    body = manifest.split('android:name(0x01010003)="org.telegram.friends.' + component + '"', 1)[1].split("        E:", 1)[0]
    assert re.search(r"android:exported.*0x0$", body, re.M), component
    if component == "CallService":
        assert re.search(r"android:foregroundServiceType.*0x40000080$", body, re.M)
    elif component == "IncomingCallActivity":
        assert re.search(r'android:taskAffinity.*"app.shenzhen.messenger.ringing"', body)
        assert re.search(r"android:excludeFromRecents.*0xffffffff$", body, re.M)
for permission in ("REQUEST_INSTALL_PACKAGES", "RECEIVE_BOOT_COMPLETED", "USE_FULL_SCREEN_INTENT", "POST_NOTIFICATIONS", "FOREGROUND_SERVICE_SPECIAL_USE",
                   "FOREGROUND_SERVICE_MICROPHONE", "VIBRATE"):
    assert '"android.permission.' + permission + '"' in manifest, permission
assert re.search(r"app.shenzhen.friends.ISOLATED.*\n.*android:value.*0xffffffff", manifest)
for forbidden in ("HomeService", "GuestService", "AccessActivity", "ReplyReceiver"):
    assert forbidden not in manifest, forbidden
panel = re.compile(r"\b(?:FriendsPanel|FriendsSettings|warmFriendsPages|WebView)\s*\(|\bPanelPage\.get\s*\(")
for source in pathlib.Path("src/main/java").rglob("*.kt"):
    assert not panel.search(source.read_text()), f"Embedded UI loader in {source}"
with zipfile.ZipFile(apk) as package:
    web_assets = [name for name in package.namelist() if name.startswith("assets/") and (
        name.startswith("assets/friends-panel/") or name.endswith((".html", ".js", ".css"))
    )]
    assert not web_assets, f"Embedded UI assets in APK: {web_assets}"
    native = {name for name in package.namelist() if name.endswith(".so")}
    lib = "lib/arm64-v8a/libszfriends_android.so"
    # Exact arm64 libraries from Tesseract4Android 4.9.0 (standard, no OpenMP).
    scanner = {
        "lib/arm64-v8a/libjpeg.so": "0e751fcd26f2a60e8b87c2da274473c6c2a26352e5a9071033f1f88a93b39308",
        "lib/arm64-v8a/libleptonica.so": "00436d8562bc833a22111a1451cf46147f05aecf8a257751e127689a1ee6e3c4",
        "lib/arm64-v8a/libpngx.so": "e70d48e405b56f1df06921c4ebbee0612140a8f2c7b0a2641fbbf6fea53eda4c",
        "lib/arm64-v8a/libtesseract.so": "bce8dcca1544d9f8708ac126c1e920bfa92481509672d8472470e8c2eebcd43c",
    }
    assert native == {lib, "lib/arm64-v8a/libszupdate.so", "lib/arm64-v8a/libandroidx.graphics.path.so", *scanner}, native
    scanner["assets/tessdata/eng.traineddata"] = "7d4322bd2a7749724879683fc3912cb542f19906c83bcc1a52132556427170b2"
    for path, expected in scanner.items():
        assert hashlib.sha256(package.read(path)).hexdigest() == expected, path
    words = pathlib.Path("../../stack/apps/pdf/portable/friends/service/identity/wordlist/friends-id-words-v1.txt")
    assert package.read(words.name) == words.read_bytes()
    for name in ["tessdata/LICENSE", "scanner-licenses/NOTICE.txt", "scanner-licenses/leptonica.txt",
                 "scanner-licenses/libjpeg.txt", "scanner-licenses/libpng.txt", "scanner-licenses/zxing.txt"]:
        assert package.read("assets/" + name), name
    assert package.read(lib) == pathlib.Path(library).read_bytes(), "Rebuild this APK with the current JNI"
    classes = b"".join(package.read(name) for name in package.namelist() if name.endswith(".dex"))
    assert b"TestUpdateHint" not in classes
    assert b"https://github.com/casimir-engineering/sz-chat/releases/latest/download/" in classes
    assert b"Lorg/telegram/ui/Components/ScaleStateListAnimator;" in classes
    for forbidden in [b"Lorg/telegram/tgnet/", b"Lorg/telegram/messenger/", b"Lcom/google/firebase/",
                      b"Lcom/google/android/gms/analytics/", b"Lcom/google/android/gms/measurement/",
                      b"Lcom/google/mlkit/", b"Lcom/facebook/appevents/", b"Lorg/telegram/friends/RoutePreviewTest;",
                      b"Lorg/telegram/friends/FriendsScannerTestKt;"]:
        assert forbidden not in classes, forbidden
    print("JNI", hashlib.sha256(package.read(lib)).hexdigest())
print("APK", hashlib.sha256(pathlib.Path(apk).read_bytes()).hexdigest())
PY
