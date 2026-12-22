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
