# SZ Chat

[Download the latest preview](https://github.com/casimir-engineering/sz-chat/releases/latest) for Android ARM64, Apple Silicon or Windows. SZ Chat uses SZ Friends for messaging, groups and calls. The clients use parts of Telegram’s open-source interface. Telegram accounts, servers and chat history are separate.

## First installation

- Android 10 or newer on ARM64 needs `SZChat-android-arm64.apk`. Open it and confirm Android’s installation prompt. This preview retains its local preview signing identity.
- Apple Silicon with macOS 26 or newer needs `SZChat-macos-arm64.zip`. Extract the archive and move SZ Chat to Applications. The app is signed with Developer ID and notarized by Apple.
- Windows 10 or 11 on a 64-bit PC needs `SZChat-windows-x64.exe`. See [Windows](#windows).

## Windows

You need Windows 11, or Windows 10 version 1809 or newer, on a 64-bit PC with an Intel or AMD processor. PCs with an ARM processor haven’t been tried.

**Install**

1. Download `SZChat-windows-x64.exe` from the [latest release](https://github.com/casimir-engineering/sz-chat/releases/latest).
2. Check that it is the published file. Open PowerShell and enter:

   ~~~powershell
   Get-FileHash "$HOME\Downloads\SZChat-windows-x64.exe"
   ~~~

   The result must be the SHA-256 that the release page shows beside the file. Capital and small letters don’t matter. If it differs, delete the file and don’t open it.
3. Open the file. This preview’s installer has no publisher certificate, so Windows can’t say who made it and may show **Windows protected your PC**. If the SHA-256 was the same, choose **More info**, then **Run anyway**. Your browser may ask about the download for the same reason.
4. Choose **Install**. SZ Chat is installed for your Windows account. You don’t need an administrator.

If Windows offers no **Run anyway**, this preview can’t be installed on that PC.

If Windows asks whether SZ Chat may use the network, allow **private networks**. Devices in the same network then connect directly. Without it, your chats still work over the internet.

**Update**

Open **My profile → Check for updates**. When the update is downloaded, choose **Restart to update**. SZ Chat closes, installs it and opens again. Your chats and unsent text stay.

**Uninstall**

Open Windows **Settings → Apps**, find SZ Chat and choose **Uninstall**. Your profile and chats stay on the PC and are there again if you install SZ Chat later. To delete them too, delete the folder `%LOCALAPPDATA%\SZChat` afterwards. If this PC is your only device, that can’t be undone.

**Not on Windows yet**

Video and screen sharing in calls, Bluetooth connections, **Text & QR** in photos and scanning with the camera. To use a QR code, choose or paste a picture of it. A link in a card that belongs to another app can’t be opened.

## iPhone builds

The [iOS client](ios/Friends/README.md) targets iOS 17 and later. It uses the same in-process Friends helper. Build it in Xcode with your own development identity. The repository contains no provisioning profiles or signed iPhone packages. Registered iPhones install SZ Chat from a private link and update it from the app.

## Contacts and calls

On Android and iOS, tap a chat title for **Contact info**. Back returns to the conversation. Open **Settings** to edit your profile, show a QR code or manage **Devices**. Device requests open directly from Chats.

In private chats you can react to a message, edit your own or delete it for everyone. These appear once every device of your friend, and each of yours, has a version that knows them. A file your friend has already saved stays with them.

To use the profile from your phone on a Mac, choose **Use my existing profile** on the Mac, enter your Friends ID and approve the Mac on your phone. **My profile → Devices** on the Mac links, renames and removes devices. The steps on a Windows PC are the same.

Android 31 and Mac 33 can send adaptive camera video on a direct Bluetooth connection. Tap **Start video** during an answered call. Incoming video opens automatically in a visible call. **Hide** stops automatic viewing. Each person controls their own camera. Speech takes priority, so the picture can slow down, pause or resume as capacity changes.

On IP links, video can fall to 32 or 48 kbps, pause for speech and return to higher quality without another call. Each direction adapts separately. On Android, software AVC can reach 720p at 24 fps on capable devices. The [two-emulator check](android/TMessagesProj_AppFriends/tools/check-adaptation.py) exercises congestion and recovery with generated camera input. Physical Bluetooth results depend on the devices and radio conditions.

On Android and, from build 30, iPhone, hold the microphone to record a voice message and let go to send it. Slide left to cancel, or slide up to keep recording without holding. Pause to listen, trim, delete or continue. If a call comes in or you leave the app, the recording waits in the chat until you send or delete it.

From Mac 44, click the microphone to record a voice message and the arrow to send it. Pause to listen, trim, delete or continue. If a call comes in or you leave the chat, the recording waits there until you send or delete it.

From Android 46 and Mac 45, choose **Show text** under a voice message to read it. The Mac needs macOS 26. The first time, your phone may ask for the microphone and download the language. Words and numbers can come out wrong, especially in Chinese.

## Chat folders

Open **Folders** in Chats and select multiple conversations. A folder can contain private chats, groups and chats from connected apps, and can have its own picture. The same conversation can appear in several folders. From Android 44, Mac 43, Windows 43 and iPhone 29, a chat in a folder shows only in its folders, no longer in the main list too. The folder’s row shows its newest message and how many are unread, and search still finds every chat. Take a chat out of its last folder, or delete the folder, and it is back in the main list. From Android 41, Mac 42 and iPhone 28, folders are the same on all devices of your profile. The assistant’s undo history stays on this device.

## Assistant

Open **Assistant** from Chats, then enter your OpenRouter API key in the assistant’s settings. The key stays in memory for the session. The default model is `openai/gpt-4.1-mini`. Choose another one from the list, which shows prices, or type its name. It must support [structured responses](https://openrouter.ai/docs/guides/features/structured-outputs) and the requested [provider routing options](https://openrouter.ai/docs/guides/routing/provider-selection).

New agents have no chat access. Give each agent access to selected chats, folders or all eligible conversations for one prompt or until revoked. A saved folder grant follows its current membership. All chats includes newly added friends and joined groups. Blocked chats and pending invitations are excluded. Titles, latest-message previews and folder names are separate choices. Sharing folder names includes the names of all folders and shows which of the selected chats belong to them. The agent sees anonymous references when titles and previews are off.

A one-prompt selection is consumed on submission. Earlier turns are excluded unless you explicitly include them again. Including earlier turns can share information from an earlier grant. Switching agents, revoking access or deleting an agent invalidates its active session. Saved agents and permissions stay on this device. Select a narrower scope if a request exceeds 2,000 chats or 256 KiB.

Choose the chats and context to share before asking the assistant to organize them. For example, select work and personal conversations and ask “Put my work chats in a Projects folder. Leave the rest alone.” The assistant can also propose app controls, such as changing relay limits or opening a settings screen. The controls depend on the client. Review the affected chats and values before applying. Discarding a proposal leaves the app unchanged.

**Undo all assistant changes** restores reversible changes made on this device. Later manual edits take precedence. Undo cannot recall an OpenRouter request, refund credits, reverse a read receipt, or recall a message or call that you separately confirmed.

OpenRouter and the chosen provider receive the prompt and any conversation history, titles, previews or folder details included in the request. These can contain private information. The app replaces internal chat and folder IDs with temporary references and requests restricted data collection and zero data retention. Account settings can affect which endpoints qualify. API usage can cost money.

## Phone assistant

On Android 16 or later, **Settings → Phone assistant** lets the assistant on your phone find chats, send messages, open a chat and prepare a call when you ask it. Reading messages is a separate choice. Both are off at first. You confirm each call. The setting is missing on phones where Android doesn’t support this yet. Gemini can’t use SZ Chat yet, because Google requires an app from Google Play.

## Other chat apps

See your chats and groups from another app in SZ Chat, and answer them there. A [connector](plugins/README.md) on your computer passes them on, encrypted for your devices. Without a connected app there are no extra tabs.

1. Show the connection code where the app is connected.
2. Tap **Scan QR code** at the top of SZ Chat and scan it, or choose a picture of it. On a phone, you can also open the code’s link.
3. Check the app’s name, then choose **Connect**.

The app gets its own tab with its icon. Its chats open and work like your other chats, and you can also add them to your own folders. Photos, files, stickers, quoted replies, members, reactions and taking a message back appear where that app offers them. Links, places and contacts show as cards. Nothing opens until you tap it. Friend requests from it are listed with your other requests. Assistant can’t see these chats.

A code works once, for 10 minutes. One scan covers every device that uses the same SZ Chat profile, including devices you add later. A device with its own profile needs its own code.

**Sent** means the other app confirmed it. **Not confirmed** means it may have been sent: check in the other app before you send it again.

**Unlink** closes the tab and keeps its messages. Connecting again brings them back, also in your own folders.

An [authorized adapter](plugins/README.md#build-an-api-adapter) can import available history with original message times using `message_timestamp_ms`. The separate [Android notification listener](plugins/android-source/README.md) runs on a dedicated unlocked emulator. It can optionally import recent messages from active notifications within the past 24 hours. Previews can be missing or shortened. Replies require a separate opt-in and a matching live Android Reply action. The source and bridge host can read the content.

## Groups

From Android 44, Mac 43, Windows 43 and iPhone 29, a group works on all devices of your profile, and whoever made it can change its name and picture. This needs every member to have updated. In a group with an older version, the app tells you.

From Android 45, Mac 45 and Windows 44, tap or click a picture in the chat list to open the page of that person, group, folder or channel. A folder or a group you created can have an icon, a photo or a picture made with your own OpenRouter key.

## Translation

From Android 44, Mac 43, Windows 43 and iPhone 29, SZ Chat can translate messages. Turn it on in **Settings → Translation**, where you also choose how it is done and see what leaves your device. On Android and Windows, it uses your own OpenRouter key. On Windows, uninstalling SZ Chat leaves that key in Windows. To remove it, choose **My profile → Translation → Forget key** first. Translating on the iPhone itself needs iOS 26.

## Paste pictures

On Android and, from build 29, iPhone, copy a picture and choose **Paste** in the message field, or insert one from your keyboard. It waits above the field until you send it. This works in every chat that takes photos, but not yet in groups you create in SZ Chat.

Your keyboard may learn from what you type. If you don’t want that on Android, turn on **Settings → Privacy → Keyboard doesn’t learn from what I type**. Some keyboards then don’t offer voice typing.

## Feedback

Tap the small tab at the edge of the screen, or the speech bubble on Mac, also over an open menu, a dialog or a call, to tell the people who make SZ Chat what went wrong or what you would like. You see the picture of your screen before it is sent. Messages, names, pictures and typed text are covered in it, unless you turn off **Hide messages and names**. You can leave the picture out. Your name and Friends ID are only sent if you choose **You can answer me**.

Feedback is encrypted on your device. Only people with the channel’s code can read it, not the relay that stores it. To read the channel, scan its code with **Scan QR code**: feedback then appears in your chats.

From Android 50, Mac 48 and Windows 47, the channel notifies you of new messages unless you mute it. So that this also works while the app is closed on your phone, our server keeps which devices read the channel until you mute or leave it. You can also write in the channel: answer a message, add a photo, and delete what you wrote. Everyone with the channel’s code can read it. The person who sent the feedback can’t see answers there, unless they have the code too. Mark an entry as done, with a few words if you like, and use **Open** to see only what is left.

On Android, **Use a screenshot instead** sends a picture you took yourself, for example of your keyboard or a notification. Nothing in it is covered, so we can read everything it shows.

To hide the tab, turn off **Settings → Feedback button**. **Settings → Send feedback** always works.

## Message info

Available from Android build 32, Mac build 34 and iOS development build 20.

Long-press a message on Android or iOS, or right-click it on Mac, then choose **Info**. The route and hop count describe Friends delivery. One direct link counts as one hop. A message through one intermediary takes two. These counts exclude Internet routers. Older messages may show **Unknown**.

**Settings → Debug mode** is off by default. It adds a local privacy note. It collects and sends no extra information. Message Info never shows names, addresses, keys, stable aliases or node lists. Upgrading removes old diagnostic records from the active database. SZ Chat disables the Friends helper’s diagnostic files and console output. Normal encrypted delivery still needs routing metadata, and traffic timing and size can be observable.

A forwarded group post shows only the **Final link** observed here. The total hop count is unknown. The creator sends no information about how the original post arrived. Sent group posts summarize acknowledged routes. If routes or counts vary, the client shows **Multiple routes** or **Unknown** as appropriate. A file’s route describes its offer.

## Bluetooth relays

In **Settings**, open **Mesh relay** on Android or **Bluetooth relays** on iOS. Mac shows relay controls directly in Settings. You can adjust Friends and BitChat forwarding separately. Both start on and require Bluetooth permission and compatible peers. Defaults are four hops, 64 KiB per picture and 1 MiB of forwarding per hour across adapters. Set the picture limit to zero for text only. The usage window is held in memory and resets when the helper restarts.

Friends prefers a live direct chat. When a recipient is unreachable, an existing Bluetooth connection to a mutual friend can carry a sealed message, signed group post or small picture. The final device verifies the sender and saves the message or accepts the picture. Only destination receipts count as delivery. Calls don't use this path.

BitChat forwarding is separate. It accepts supported encrypted packet types, their fragments and Noise handshakes. Public text, unencrypted file transfers and calls are excluded. It does not turn a BitChat user into a Friends contact. Forwarding depends on available Bluetooth packet sizes and operating system restrictions. On iOS, BitChat relay discovery runs only in the foreground.

See the [radio integration notes](stack/apps/pdf/portable/friends/docs/sealed-radio.md) for protocol details, metadata and the future LoRa and Reticulum adapter boundary.

## Updates

On iPhone, **Settings → App updates** shows your installation channel. On a registered iPhone, tap **Update now** when a new version is offered, then **Install on iPhone** on the page that opens, and confirm. Your chats stay. SZ Chat looks for updates on GitHub first, then on the Friends mirrors. A build you made yourself in Xcode is updated from your Mac. See [iPhone updates](ios/Friends/README.md#iphone-updates).

Android 30 and Mac 32 support two configured HTTPS mirrors for signed updates. SZ Chat checks GitHub first. If the check or download fails, it can try the Friends mirrors at `friends.meerkat.orgabots.com` and `friends-iroh.numberslabs.com`. The same release signature, build, file integrity and app signing checks apply everywhere.

Android 29 and Mac 31 only check GitHub. If that service is blocked, install a newer signed package manually once. Earlier previews also need a manual upgrade. Keep the existing app data and use the same signing identity.

Open **Settings → App updates** on Android or **My profile → Check for updates** on Mac and Windows. The apps check daily and when a connected Friends peer advertises a newer build. Android can schedule downloads in the background and lets you turn off **Auto-download**. The Mac checks while running and catches up on wake or launch. Choose when to install.

## Read a photo

On Android, iPhone and Mac, open a received photo and choose **Text & QR**. Recognition runs on the device. The bundled Android text model is English. Select a passage or use the copy button for the text or an individual QR code. Links stay closed. Review any copied text before using it.

## Notifications

Allow notifications after opening the app. On Android and Mac, direct messages and group posts can show sender names and previews. Open the chat from a banner, reply inline, or mark the conversation as read. The chat you’re reading stays quiet. Review your system’s lock-screen preview settings if your device is shared.

- On Android, messages, files and calls arrive while the app is closed and after the phone restarts. To silence them, turn off **Settings → Notifications and sounds → Show notifications**. Full-screen access lets the app present call controls on a locked phone. On phones without Google Play services, allow SZ Chat to keep working while the phone sleeps when it asks. To hide its standing notification, open **Connection status** on the same page and turn off just that channel in Android settings. This leaves message and call alerts on. After **Force stop** in Android settings, open SZ Chat once to receive anything again.
- On iOS, alerts hide names and message contents. CallKit can ring while the app is connected. Development builds can enable wakeups for messages and direct calls with APNs provisioning and a compatible Friends host. Whole-screen sharing requires a signed ReplayKit extension and shared App Group. Without these capabilities, the app uses local alerts and shares only SZ Chat. See [iOS setup and device checks](ios/Friends/README.md).
- On Windows, closing the window keeps SZ Chat running next to the clock, and messages still arrive. Right-click its icon there and choose **Quit SZ Chat** to stop. To have it running after you start your PC, turn on **My profile → Open SZ Chat when I sign in to Windows**.
- On Mac, closing the window keeps SZ Chat running. Quitting stops incoming alerts. Choose **Answer** or **Decline** on a call notification. Clicking the banner opens the call panel without answering.

This developer preview has incomplete Telegram feature coverage and has not been independently audited. Use test accounts. Calls connect directly when they can and through a relay when nothing else works. They stay end-to-end encrypted. Both people need a current version for that. Network conditions and operating system background limits can affect connectivity.

## Build from source

This repository contains the client build inputs, the changed Friends implementation, the selected upstream sources and the [release tools](updates/README.md). Keep the directories together. The Swift sources under ios are shared with macOS.

- [Android prerequisites and tests](android/TMessagesProj_AppFriends/README.md). From the repository root run `./android/TMessagesProj_AppFriends/build.sh :assemblePreview :testDebugUnitTest` and `./android/TMessagesProj_AppFriends/verify-preview.sh`.
- [iOS prerequisites and simulator tests](ios/Friends/README.md). Run `cd ios/Friends && ./build.sh` for the simulator. For a locally signed development build use `python3 -B device.py` from that directory.
- [Mac prerequisites and tests](desktop/SZChat/README.md). Run `./desktop/SZChat/build.sh` with a Developer ID Application identity or `SZCHAT_LOCAL_ONLY=1 ./desktop/SZChat/build.sh` for a local test build.
- Windows builds run on GitHub: see the [Windows workflow](.github/workflows/windows.yml) for the steps, with Qt 6.8.3, Visual Studio 2022, Rust and Inno Setup 6.
- [Release verification and emulator tests](updates/README.md). The public verification key is in [release-public.pem](updates/release-public.pem). Private signing keys are excluded.

The iOS client uses the bubble renderer and, for voice messages, the moving button shapes from [Telegram for iOS](https://github.com/TelegramMessenger/Telegram-iOS). The Android and desktop clients include modified source and UI resources from [Telegram Android](https://github.com/DrKLO/Telegram) and [Telegram Desktop](https://github.com/telegramdesktop/tdesktop). See [Android license](android/LICENSE), [desktop license](desktop/LICENSE), [desktop notices](desktop/LEGAL), [Friends license](stack/apps/pdf/portable/friends/LICENSE) and [Friends notices](stack/apps/pdf/portable/friends/NOTICE). Third-party components retain their respective terms.
