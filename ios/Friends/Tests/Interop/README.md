# iOS and Android interop

Use two new disposable profiles. This test sends messages, answers calls and can share the entire Android emulator screen. Keep other apps and accounts off both devices. Use English. Do not use a personal contact, USB device, development phone or desktop identity.

1. Start a dedicated ARM64 iOS simulator whose name starts with `SZ Chat Interop `. Start a silent API 35 `szlan` AVD with a virtual camera, `-no-audio`, 720×1600 and 300 dpi. Install the Android ARM64 preview. Enable its notifications, microphone and camera permissions. Keep both screens awake. Set the Android test name to CrossAndroid.
2. In `ios/Friends`, run `./build.sh` then `python3 Tests/Interop/prepare.py`. This copies the app into a private temporary project, prints its path and builds a simulator-only application with bundle ID `app.shenzhen.messenger.interop`. Change to the printed directory. Set `SIM` to the dedicated simulator UDID and `AVD` to the emulator serial. Never use the implicit booted device.
3. From that project run the following once on a fresh simulator. The UI test handles only the system notification permission alert. Microphone permission allows the normal call preflight to run. Audio is generated in memory.

```sh
xcodebuild -quiet -project SZMessenger.xcodeproj -scheme SZMessenger \
  -only-testing:SZChatUITests/LocalAlerts -destination "platform=iOS Simulator,id=$SIM" \
  -parallel-testing-enabled NO -collect-test-diagnostics never -derivedDataPath DerivedData -configuration Debug test
xcrun simctl privacy "$SIM" grant microphone app.shenzhen.messenger.interop
xcrun simctl launch --terminate-running-process "$SIM" app.shenzhen.messenger.interop -messageSounds NO
```

4. Set the iOS name to CrossIOS. Pair only these two test accounts through Add friends. Confirm both requests if prompted. Leave iOS on Chats, with notifications enabled. On Android open the CrossIOS conversation. The call must establish a direct internet route. It is fine to start without one. Remove any discovery bridges and port forwards before starting. Pairing is a prerequisite and is outside the assertions.
5. Return to `ios/Friends` and run `python3 Tests/Interop/run.py --simulator "$SIM" --android "$AVD" --cold-call --video`. The cold-call check places a call before sending a message. Check that the starting route in the log is `none` to prove a cold start. Omit `--video` to skip the visual media paths. If interrupted, end the call before rerunning. Discard both dedicated test devices and the generated project after testing.

The Android preview runs normally. The iOS test build uses production Friends, messaging, notification, media, codec and call state code. It replaces the audio device with a generated PCM source and a decode counter, skips CallKit registration, and feeds generated frames to the camera and screen encoders. Production targets exclude these test files. The runner checks the helper's wake capability and account binding, direct two-way messages, iOS generic silent alerts and withdrawal, focused chat suppression, incoming calls from each app, sustained audio counters, optional remote rendering, Android MediaProjection, and answering a background Android call from its notification.

These checks do not measure voice or picture quality, test Apple's remote delivery, prove locked-phone behavior or exercise the physical iOS broadcast picker. Use the [device checks](../../README.md) for those paths.

## Isolated Android and iOS loopback

The two emulator networks do not share a Bonjour browser. Passing only the Android service to iOS can leave messages working on the initial chat channel while Android cannot establish a separate authenticated call path. This mode passes both devices’ current service records to the other test client. The iOS listener binds to 127.0.0.1. ADB forward and reverse mappings carry TCP. The Android debug receiver runs only on an emulator. Neither media nor authentication uses fixtures in the network path.

1. Use fresh disposable devices matching step 1 above. Install the current **debug** APK with the emulator-only InteropReceiver. Grant notification, microphone and camera access in the silent AVD, set its name to CrossAndroid, open Nearby and choose **Show for 5 min**. Keep it on that screen. Set `SIM` and `AVD` as above.
2. In `ios/Friends`, build the simulator once to generate the plugin sources. Then run these commands.

```sh
DIR=$(python3 -B Tests/Interop/prepare.py --loopback)
xcrun simctl install "$SIM" "$DIR/DerivedData/Build/Products/Debug-iphonesimulator/SZMessenger.app"
xcrun simctl privacy "$SIM" grant microphone app.shenzhen.messenger.interop
xcrun simctl launch --terminate-running-process "$SIM" app.shenzhen.messenger.interop -messageSounds NO
python3 -B Tests/Interop/run.py --simulator "$SIM" --android "$AVD" --loopback --pair --video
```

3. The runner verifies the comparison code before accepting the request, tests messaging, then calls from Android to iOS and from iOS to the background AVD. It checks the reported TCP carrier, capture and playback counters, iOS auto-view and Android renderer updates. A second run can omit `--pair` with CrossIOS open on the AVD. Rebuild the original online iOS simulator archive after testing.

The bridge omits QUIC advertisements because the ADB mappings support TCP. This test cannot establish UDP, ICE, Bluetooth, public network, APNs, real capture or call quality results. The video paths use the Android virtual camera, Android MediaProjection on the test AVD and generated frames for both iOS sources.
