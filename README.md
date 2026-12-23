# SZ Chat

[Download the latest preview](https://github.com/casimir-engineering/sz-chat/releases/latest) for Android ARM64 or Apple Silicon. SZ Chat uses SZ Friends for messaging, groups and direct calls. The clients use parts of Telegram’s open-source interface. Telegram accounts, servers and chat history are separate.

## First installation

- Android 10 or newer on ARM64 needs `SZChat-android-arm64.apk`. Open it and confirm Android’s installation prompt. This preview retains its local preview signing identity.
- Apple Silicon with macOS 26 or newer needs `SZChat-macos-arm64.zip`. Extract the archive and move SZ Chat to Applications. This Developer ID build is unnotarized. macOS may block first launch.

## iOS development builds

The [iOS client](ios/Friends/README.md) targets iOS 17 and later. It uses the same in-process Friends helper. Build it in Xcode with your own development identity. The repository contains no provisioning profiles or signed iPhone packages. iOS uses the system’s app distribution and signing model.

## Contacts and calls

On Android and iOS, tap a chat title for **Contact info**. Back returns to the conversation. Open **Settings** to edit your profile, show a QR code or manage **Devices**. Device requests open directly from Chats.

Android 31 and Mac 33 can send adaptive camera video on a direct Bluetooth connection. Tap **Start video** during an answered call. Incoming video opens automatically in a visible call. **Hide** stops automatic viewing. Each person controls their own camera. Speech takes priority, so the picture can slow down, pause or resume as capacity changes.

On IP links, video can fall to 32 or 48 kbps, pause for speech and return to higher quality without another call. Each direction adapts separately. On Android, software AVC can reach 720p at 24 fps on capable devices. The [two-emulator check](android/TMessagesProj_AppFriends/tools/check-adaptation.py) exercises congestion and recovery with generated camera input. Physical Bluetooth results depend on the devices and radio conditions.

## Message info

Available from Android build 32, Mac build 34 and iOS development build 20.

Long-press a message on Android or iOS, or right-click it on Mac, then choose **Info**. The route and hop count describe Friends delivery. One direct link counts as one hop. A message through one intermediary takes two. These counts exclude Internet routers. Older messages may show **Unknown**.

**Settings → Debug mode** starts off. Turn it on to save the available node names, Friends device addresses and transport details locally for new deliveries. Turn it off to remove those details from the local database. Debug mode does not change what the transport sends. You can page through nodes in large groups.

When the group creator forwards a post, the route shows both legs in order. For example, **Bluetooth → Local network** means the creator received the post over Bluetooth and forwarded it over the local network. The creator reports the first transport and count. Private socket addresses and relay identities from that leg stay on the creator’s device. If the creator uses an older version, the first leg and total hop count can be unknown. Sent group posts summarize acknowledged recipients. Multiple transports are labeled **Multiple routes**. The client leaves an ambiguous hop count unknown. For a changing connection, the record describes the selected transport at receipt or acknowledgment. A file’s record describes its offer.

## Bluetooth relays

In **Settings**, open **Mesh relay** on Android or **Bluetooth relays** on iOS. Mac shows relay controls directly in Settings. You can adjust Friends and BitChat forwarding separately. Both start on and require Bluetooth permission and compatible peers. Defaults are four hops, 64 KiB per picture and 1 MiB of forwarding per hour across adapters. Set the picture limit to zero for text only. The usage window is held in memory and resets when the helper restarts.

Friends prefers a live direct chat. When a recipient is unreachable, an existing Bluetooth connection to a mutual friend can carry a sealed message, signed group post or small picture. The final device verifies the sender and saves the message or accepts the picture. Only destination receipts count as delivery. Calls stay direct.

BitChat forwarding is separate. It accepts supported encrypted packet types, their fragments and Noise handshakes. Public text, unencrypted file transfers and calls are excluded. It does not turn a BitChat user into a Friends contact. Forwarding depends on available Bluetooth packet sizes and operating system restrictions. On iOS, BitChat relay discovery runs only in the foreground.

See the [radio integration notes](stack/apps/pdf/portable/friends/docs/sealed-radio.md) for protocol details, metadata and the future LoRa and Reticulum adapter boundary.

## Updates

Android 30 and Mac 32 support two configured HTTPS mirrors for signed updates. SZ Chat checks GitHub first. If the check or download fails, it can try the Friends mirrors at `friends.meerkat.orgabots.com` and `friends-iroh.numberslabs.com`. The same release signature, build, file integrity and app signing checks apply everywhere.

Android 29 and Mac 31 only check GitHub. If that service is blocked, install a newer signed package manually once. Earlier previews also need a manual upgrade. Keep the existing app data and use the same signing identity.

Open **Settings → App updates** on Android or **My profile → Check for updates** on Mac. The apps check daily and when a connected Friends peer advertises a newer build. Android can schedule downloads in the background and lets you turn off **Auto-download**. The Mac checks while running and catches up on wake or launch. Choose when to install.

## Notifications

Allow notifications after opening the app. On Android and Mac, direct messages and group posts can show sender names and previews. Open the chat from a banner, reply inline, or mark the conversation as read. The chat you’re reading stays quiet. Review your system’s lock-screen preview settings if your device is shared.

- On Android, keep **Settings → Notifications and sounds → Background calls** enabled for incoming calls while other apps are open. Full-screen access lets the app present call controls on a locked phone. Android can delay or stop background work.
- On iOS, alerts hide names and message contents. CallKit can ring while the app is connected. Development builds can enable wakeups for messages and direct calls with APNs provisioning and a compatible Friends host. Whole-screen sharing requires a signed ReplayKit extension and shared App Group. Without these capabilities, the app uses local alerts and shares only SZ Chat. See [iOS setup and device checks](ios/Friends/README.md).
- On Mac, closing the window keeps SZ Chat running. Quitting stops incoming alerts. Choose **Answer** or **Decline** on a call notification. Clicking the banner opens the call panel without answering.

This developer preview has incomplete Telegram feature coverage and has not been independently audited. Use test accounts. Direct calls need a working peer connection. Network conditions and operating system background limits can affect connectivity.

## Build from source

This repository contains the client build inputs, the changed Friends implementation, the selected upstream sources and the [release tools](updates/README.md). Keep the directories together. The Swift sources under ios are shared with macOS.

- [Android prerequisites and tests](android/TMessagesProj_AppFriends/README.md). From the repository root run `./android/TMessagesProj_AppFriends/build.sh :assemblePreview :testDebugUnitTest` and `./android/TMessagesProj_AppFriends/verify-preview.sh`.
- [iOS prerequisites and simulator tests](ios/Friends/README.md). Run `cd ios/Friends && ./build.sh` for the simulator. For a locally signed development build use `python3 -B device.py` from that directory.
- [Mac prerequisites and tests](desktop/SZChat/README.md). Run `./desktop/SZChat/build.sh` with a Developer ID Application identity or `SZCHAT_LOCAL_ONLY=1 ./desktop/SZChat/build.sh` for a local test build.
- [Release verification and emulator tests](updates/README.md). The public verification key is in [release-public.pem](updates/release-public.pem). Private signing keys are excluded.

The iOS client uses the bubble renderer from [Telegram for iOS](https://github.com/TelegramMessenger/Telegram-iOS). The Android and desktop clients include modified source and UI resources from [Telegram Android](https://github.com/DrKLO/Telegram) and [Telegram Desktop](https://github.com/telegramdesktop/tdesktop). See [Android license](android/LICENSE), [desktop license](desktop/LICENSE), [desktop notices](desktop/LEGAL), [Friends license](stack/apps/pdf/portable/friends/LICENSE) and [Friends notices](stack/apps/pdf/portable/friends/NOTICE). Third-party components retain their respective terms.
