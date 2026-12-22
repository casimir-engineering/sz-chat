# SZ Chat

[Download the latest preview](https://github.com/casimir-engineering/sz-chat/releases/latest) for Android ARM64 or Apple Silicon. SZ Chat uses SZ Friends for messaging, groups and direct calls. The clients use parts of Telegram’s open-source interface. Telegram accounts, servers and chat history are separate.

## First installation

- Android 10 or newer on ARM64 needs `SZChat-android-arm64.apk`. Open it and confirm Android’s installation prompt. This preview retains its local preview signing identity.
- Apple Silicon with macOS 26 or newer needs `SZChat-macos-arm64.zip`. Extract the archive and move SZ Chat to Applications. This Developer ID build is unnotarized. macOS may block first launch.

## Updates

Android 30 and Mac 32 support two configured HTTPS mirrors for signed updates. SZ Chat checks GitHub first. If the check or download fails, it can try the Friends mirrors at `friends.meerkat.orgabots.com` and `friends-iroh.numberslabs.com`. The same release signature, build, file integrity and app signing checks apply everywhere.

Android 29 and Mac 31 only check GitHub. If that service is blocked, install a newer signed package manually once. Earlier previews also need a manual upgrade. Keep the existing app data and use the same signing identity.

Open **Settings → App updates** on Android or **My profile → Check for updates** on Mac. The apps check daily and when a connected Friends peer advertises a newer build. Android can schedule downloads in the background and lets you turn off **Auto-download**. The Mac checks while running and catches up on wake or launch. Choose when to install.

## Notifications

Allow notifications after opening the app. Direct messages and group posts can show sender names and previews. Open the chat from a banner, reply inline, or mark the conversation as read. The chat you’re reading stays quiet. Review your system’s lock-screen preview settings if your device is shared.

- On Android, keep **Settings → Background calls** enabled for incoming calls while other apps are open. Full-screen access lets the app present call controls on a locked phone. Android can delay or stop background work.
- On Mac, closing the window keeps SZ Chat running. Quitting stops incoming alerts. Choose **Answer** or **Decline** on a call notification. Clicking the banner opens the call panel without answering.

This developer preview has incomplete Telegram feature coverage and has not been independently audited. Use test accounts. Direct calls need a working peer connection. Network conditions and operating system background limits can affect connectivity.

## Build from source

This repository contains the client build inputs, the changed Friends implementation, the selected upstream sources and the [release tools](updates/README.md). Keep the directories together. The Swift sources under ios are shared with macOS.

- [Android prerequisites and tests](android/TMessagesProj_AppFriends/README.md). From the repository root run `npm ci --ignore-scripts --prefix stack/apps/3d` to install the panel dependencies without running the separate 3D app’s asset scripts. Then run `./android/TMessagesProj_AppFriends/build.sh :assemblePreview :testDebugUnitTest` and `./android/TMessagesProj_AppFriends/verify-preview.sh`.
- [Mac prerequisites and tests](desktop/SZChat/README.md). Run `./desktop/SZChat/build.sh` with a Developer ID Application identity or `SZCHAT_LOCAL_ONLY=1 ./desktop/SZChat/build.sh` for a local test build.
- [Release verification and emulator tests](updates/README.md). The public verification key is in [release-public.pem](updates/release-public.pem). Private signing keys are excluded.

The Android and desktop clients include modified source and UI resources from [Telegram Android](https://github.com/DrKLO/Telegram) and [Telegram Desktop](https://github.com/telegramdesktop/tdesktop). See [Android license](android/LICENSE), [desktop license](desktop/LICENSE), [desktop notices](desktop/LEGAL), [Friends license](stack/apps/pdf/portable/friends/LICENSE) and [Friends notices](stack/apps/pdf/portable/friends/NOTICE). Third-party components retain their respective terms.
