# SZ Chat

[Download the latest preview](https://github.com/casimir-engineering/sz-chat/releases/latest) for Android ARM64 or Apple Silicon. SZ Chat uses SZ Friends for messaging, groups and direct calls. The clients use parts of Telegram’s open-source interface. Telegram accounts, servers and chat history are separate.

## First installation

- Android 10 or newer on ARM64 needs `SZChat-android-arm64.apk`. Open it and confirm Android’s installation prompt. This preview retains its local preview signing identity.
- Apple Silicon with macOS 26 or newer needs `SZChat-macos-arm64.zip`. Extract the archive and move SZ Chat to Applications. This Developer ID build is unnotarized. macOS may block first launch.

Android build 29 and Mac build 31 introduce in-app updates. Install this release manually once if you have an earlier preview. Keep your existing app data. A build signed with a different identity cannot upgrade the existing installation.

Choose **Settings → App updates** on Android or **My profile → Check for updates** on Mac. The clients check GitHub daily and when a connected Friends peer advertises a newer release. Android schedules network jobs and lets you turn off auto-download. Mac checks while running and catches up on wake or launch. Both apps verify signed metadata, package integrity and signing identity before offering installation. Confirm installation when convenient.

This developer preview has incomplete Telegram feature coverage and has not been independently audited. Use test accounts. Direct calls need a working peer connection. Network conditions and operating system background limits can affect connectivity.

## Build from source

This repository contains the client build inputs, the changed Friends implementation, the selected upstream sources and the [release tools](updates/README.md). Keep the directories together. The Swift sources under ios are shared with macOS.

- [Android prerequisites and tests](android/TMessagesProj_AppFriends/README.md). From the repository root run `npm ci --ignore-scripts --prefix stack/apps/3d` to install the panel dependencies without running the separate 3D app’s asset scripts. Then run `./android/TMessagesProj_AppFriends/build.sh :assemblePreview :testDebugUnitTest` and `./android/TMessagesProj_AppFriends/verify-preview.sh`.
- [Mac prerequisites and tests](desktop/SZChat/README.md). Run `./desktop/SZChat/build.sh` with a Developer ID Application identity or `SZCHAT_LOCAL_ONLY=1 ./desktop/SZChat/build.sh` for a local test build.
- [Release verification and emulator tests](updates/README.md). The public verification key is in [release-public.pem](updates/release-public.pem). Private signing keys are excluded.

The Android and desktop clients include modified source and UI resources from [Telegram Android](https://github.com/DrKLO/Telegram) and [Telegram Desktop](https://github.com/telegramdesktop/tdesktop). See [Android license](android/LICENSE), [desktop license](desktop/LICENSE), [desktop notices](desktop/LEGAL), [Friends license](stack/apps/pdf/portable/friends/LICENSE) and [Friends notices](stack/apps/pdf/portable/friends/NOTICE). Third-party components retain their respective terms.
