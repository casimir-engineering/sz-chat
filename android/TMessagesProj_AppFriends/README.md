# SZ Chat for Android

An independent Android app target in the Telegram Android checkout. It uses the
Friends Android plugin, JNI and Rust core from the sibling stack checkout.
The launcher, chat list and conversation screens are native Kotlin/Compose.
The Gradle source filter imports Telegram's day/night themes, wallpaper, icon
resources, input fixes and animation classes. No Telegram identity, MTProto
engine, Telegram services or Firebase dependencies are part of this APK.
The upstream Telegram build and its original source remain separate.

## Build

The build expects this repository and the Shenzhen stack under the same
parent directory, named `android` and `stack`. Use JDK 17, Android SDK 37,
NDK with cargo-ndk, rustup stable with the aarch64-linux-android target,
and Python 3. The helper script uses
the Gradle 9.9 wrapper in this directory. Run from this directory.

```sh
./build.sh :assemblePreview :assembleDebug :assembleDebugAndroidTest testDebugUnitTest lintDebug
./verify-preview.sh
```

The script rebuilds the JNI library when Rust sources change unless
you set `FRIENDS_SO` to supply a prebuilt library. The preview is
`build/outputs/apk/preview/SZMessenger-preview.apk` for ARM64 Android 10 or
later. This non-debuggable preview uses the local test signing key. It is
not a store release. A different signing key cannot update it in place.
The verifier checks the APK signature, JNI bytes, disabled backup, disabled
cleartext support, isolated identity, native library list and absence of
known Telegram and analytics namespaces.

## App updates

**Settings → App updates** shows the installed build. Android 30 adds fallback to [two fixed HTTPS mirrors](../../updates/README.md#signed-mirrors) if the GitHub check or download fails. Each source uses the same release key. Relay redirects are rejected. Android 29 checks GitHub only. If GitHub is blocked, install a newer signed build manually once. Keep the existing app data.

A persisted daily network job checks the latest GitHub release. Android can delay jobs while idle. Opening the app catches up on overdue checks. Connected Friends peers can also prompt a check by advertising a higher build number. A peer cannot supply a URL or package.

Turn off **Auto-download** to download individual builds manually. Interrupted transfers resume across process restarts. The app verifies the release signature, size, hash, package, signer, SDK compatibility and increasing build number. Tap **Install update** to confirm with Android. If Android asks to allow installs from this app, return and tap **Install update** again. Finish any active call first.

See [updater verification](../../updates/README.md) for the isolated phone and tablet tests.

## Phone assistant

On Android 16 and later SZ Chat offers its actions to the phone's assistant through [AppFunctions](https://developer.android.com/ai/appfunctions), Android's counterpart to MCP tools. All of them are off until the person turns them on under **Settings → Phone assistant**. The setting appears only where Android lists app functions.

| Function | Does | Setting |
| --- | --- | --- |
| `findChats` | Finds friends and groups by name, or only unread chats | Find chats, message and call |
| `sendMessage` | Sends a text at once | Find chats, message and call |
| `openChat` | Opens a chat | Find chats, message and call |
| `prepareVoiceCall` | Opens the call confirmation. The person starts the call | Find chats, message and call |
| `readMessages` | Reads the latest messages. They stay unread | Read messages |

The phone must be unlocked. Conversations of linked apps are not offered. Chat IDs are derived per account and reveal no Friends ID. Android lets only assistants with its `EXECUTE_APP_FUNCTIONS` permission call an app. Gemini also requires the app to be on Google Play and registered in Google's Connected Console, which SZ Chat is not yet.

`PhoneAssistant.kt` holds the functions and `res/xml/app_metadata.xml` the description that assistants read.

## Scanning a Friends ID

Choose **Scan ID or QR code** to use the back camera or **Choose image** to
read a picture selected through Android. Align printed words with the
center guide. Review the recognized ID before sending any request. An ID
alone does not verify the other person's identity.

Camera2 sends preview frames only to the viewfinder and an in-process
analyzer. ZXing 3.5.4 reads plain two- or three-word Friends ID QR codes.
The decoded QR must match the canonical spelling, apart from case, an
optional @ prefix and Unicode hyphens. Tesseract4Android 4.9.0 reads printed
text using the bundled English model. It copies only the model to private
no-backup storage. No runtime downloads, remote OCR or scanning intents
are used. The scanner takes a temporary image grant, does not keep it,
and never saves camera frames or copies the selected picture to disk.

Gradle resolves only the Tesseract4Android module from JitPack. The standard
AAR has SHA-256 `bce5d6413a1a5ae3d7240033fbbc851ba3217d0a08d9769400e17a077f42cb2a`.
The APK verifier checks the four native OCR library hashes, the pinned
model digest, the Friends word list and the scanner notices packaged
under `assets/scanner-licenses` and `assets/tessdata`.

To test without accessing a personal account, build the preview and test
APK with `./build.sh :assemblePreview :assembleDebugAndroidTest`. Select the
phone with `ANDROID_SERIAL` and run `tools/check-id.sh`. The script runs the
packaged recognizer on generated light and dark images, a rotated frame
and QR samples. It uses temporary files and leaves the camera closed.

## What works

- Each installation has its own Friends account. **Add friends** in the
  header or **New message** opens the ID field directly. Type or scan
  the ID, review it, then tap **Send request**.
- In **Settings** choose **Edit profile**, **My QR code** or **Devices**.
  **Devices** lists the linked devices and pending approvals. Device
  requests also have their own entry in Chats.
- Tap a chat title for **Contact info**. Back returns to the same conversation.
  Profile, QR, device linking, notification preferences, data management,
  shared files and contact actions use native screens. The preview verifier
  rejects bundled panel assets and embedded panel loaders.
- **Add friends** also shows friend requests and visible people nearby. Its
  button carries the number of waiting requests. **Invite** sends a
  request. **Compare** shows the code from the private conversation preview
  without marking any messages read. Accept, decline or withdraw on this page.
  **Chat** opens the native conversation. Back returns to Chats.
- Requests can remain after discovery ends. **Friend requests** also includes
  requests by ID. An unverified ID carries a warning. Only accept if the
  codes on both screens match. The `nearby.requests` capability provides the
  request direction and warning directly from Friends.
- Opening **Add friends** starts discovery. Your name and photo become visible to
  strangers only when you choose **Show for 5 min**. Visibility can continue
  after you leave the page. Select **Stop** to end it early.
- Chat titles and excerpts, local message and file search, unread indicators,
  drafts during navigation, text and attachments, file
  acceptance, in-app previews, retry and more actions use the Friends helper.
  The store owns the outbox. A pending message carries one retry token.
- Connection glyphs come from Friends and update from the helper's route
  and nearby snapshots in both the list and chat. Active transfers use
  route colors. Idle routes use the secondary text color. A VPN adds a
  shield. The accessible description includes the helper's route words.
- The app runs Friends in isolated mode and keeps received files in private
  storage. It disables guest IPC, public Downloads, automatic backups,
  screen capture, WebView metrics and generated notification replies. User-written inline replies are available. System
  notifications can contain sender names and message previews.
  The isolated plugin rejects external file opening, sharing, locating and
  URL handoffs. The native viewer previews common images and text in process.
  A picture leaves private storage only when the person taps **Save** or **Share**
  in the viewer. A tap on a link in a message opens it in the phone's browser.
  Android, user clipboard actions,
  enabled accessibility services and keyboards remain trusted. Private storage is
  not a claim of separate database encryption.
- Message fields let the keyboard learn and offer voice typing, as in other
  apps. **Settings → Privacy** can ask the keyboard not to. Some keyboards hide
  voice typing then. The field for the OpenRouter key always asks.
- Pictures pasted into a message field, or sent there by the keyboard, are copied
  into private storage at once, without the place where they were taken. They wait
  above the field until **Send**.
- SZ Chat disables native Friends diagnostics at startup. The app build
  removes Android bridge logs. Media counters are available only in debug
  builds for emulator testing.
- Offline mailbox delivery depends on a compatible host, published device
  keys and authorized peers. A locally queued item is not proof of relay
  acceptance or of delivery to another device.

## Appearance and conversations

- Open Settings → Appearance. Day and Night override the system setting. Sunset uses the SZ Launcher sky model and city list, with a time-zone default and manual city picker. Sunset changes the wallpaper through dawn and dusk. Its light and dark threshold matches the launcher. It never reads launcher preferences or requests location. The toolbar toggle chooses Day or Night directly.
- Adjust message text size, bubble corners and wallpaper pattern in the same screen. The sample uses the active wallpaper and bubble settings. The app retains Telegram easing, spring animations on replies and animated message placement.
- A chat with unread messages opens at the first of them, below the line **New messages**. Earlier messages load while you scroll, the day stays at the top, and the button to the newest message shows how many new ones are further down.
- Tap and hold a chat to pin, archive, mark unread locally or discard a draft. Tap and hold a message to reply, forward, copy or delete it on this phone, or choose **Select** to copy, forward or delete several. **Mute** a chat there or in its contact info, for an hour, 8 hours, until tomorrow or always. It holds on all your devices; the phone you muted it on ends it. In **Chats**, swipe a chat to the right a short way to pin it, further to archive it. Hold a pinned chat and move it to change the order. Swipe a bubble left to quote it. Quotes are plain text inside the encrypted message. The receiver cannot prove the quoted author or content. Forwarding requires an explicit destination and confirmation. A photo or video is sent with a small still picture, which the other side sees before the file arrives.
- Voice messages work as in Telegram: hold the microphone to record, let go to send, slide left to cancel, slide up to go on without holding. Pause shows the recording to play, trim, delete or continue. The permission is asked for at the first hold. A call, another app or a dark screen ends a recording and keeps it in the draft; it is never sent by itself. Files are AAC-LC in `Voice-….m4a`, 44.1 kHz mono, in app-private storage. The library and older apps know a voice message by that name. The drawings and measures come from Telegram's `ChatActivityEnterView`; `BlobDrawable` and `Stardust` are compiled from its source with two lines changed on the way (see `uiSources`). From build 46 **Show text** under one writes down what is said. The phone's own recognizer does it, after the person allowed the microphone; where a phone has none, OpenRouter can, with the person's key and after asking.
- The local draft index, retry tokens, pins and archive use an Android Keystore AES-GCM key. Staging copies of attachments and the underlying Friends database use private app storage. Account ID changes isolate old drafts. Up to three read-only previews are subscribed while foregrounded, with a bounded, memory-only cache. Preloading does not open chats or mark messages read. Opening Nearby can prompt for discovery access.

## Chat folders and Assistant

Hold a conversation, tap more friends or groups, then choose **Add to folder**.
**Settings → Chat folders** lets you rename, reorder and delete folders and give them
a picture. With a helper that sends `folders_revision` they are the same on all of the
person's devices. Deleting a folder keeps its chats. A folder is a row in
Chats with its newest message and its unread count, sorted by time like a chat. Tap it
to see its chats. From build 44 a chat in a folder shows there only, and a search still
finds it. A chat can be in more than one folder. From build 45 a tap on a
picture in the list opens that folder's, group's, channel's or person's page, where the
picture of a folder or of your own group can be a photo, an icon on a color, or one that
an OpenRouter model makes with your own key.

Tap the round **Assistant** button above the pencil or select chats and tap **Ask Assistant**.
Tap **Choose agent** to create, rename, switch or delete an agent. Each agent has
a model and separate access on this device. The initial model is
`openai/gpt-4.1-mini`. **Choose a model** loads OpenRouter's public list with prices,
without the key and with nothing about the person. A name can also be typed. Open **Assistant settings** to enter your OpenRouter key.
The app keeps the key and transcript in memory. Switching, editing or deleting
the active agent, changing saved access or leaving the account clears both.
Entering a key does not send anything.

Agents start with no access. Use the attachment button to choose individual chats,
folders or **All chats**. Folder access follows membership. All chats includes
archived and future chats. Requests, invitations and blocked contacts are excluded.
Choose **Next prompt only** or **Until revoked**. Use **Access → Revoke** to
clear saved access. Tap **Remove shared context** to clear a temporary selection.

The app uses temporary references unless you allow titles or previews. These
permissions apply independently to each selection. Folder names and selected
memberships have their own switch. The last 12 visible Assistant messages can be
included for a single prompt. Review each request before sending. The request can
include up to 2,000 chats, subject to a 256 KiB size limit.

The app sends approved content and supported controls to OpenRouter over HTTPS.
OpenRouter and the model provider can read that content. Requests can cost
credits. The app requests private routing and structured replies, and disables
redirects and caching.

Assistant shows proposed changes before **Apply**. It can organize folders,
pin or archive conversations, save unsent drafts and change supported appearance,
call, notification and relay preferences. To send a message or place a call,
use the regular chat controls yourself. **Undo all assistant changes** restores
saved changes, preserving later manual edits. Opening a chat can mark it read.
Undo cannot recall requests or reverse actions you performed yourself.

## Search and message details

Use **Search chats** in the inbox or **Search messages** inside a conversation. Direct and group results can jump to an older page. Use the arrows to move between matches and **Newest messages** to return to the latest page.

Hold a message and select **Info** to see the route and a known hop count. A forwarded post shows only its **Final link**.

Lists to pick from have a search field from six entries on (`ListSearch.kt`). It ignores
capitals and accents.

## People, shared links and stickers

Tap a member, a sender's name in a group or the title of a private chat to see that person's
picture, name and, where known, Friends ID, username and phone number, each with **Copy**.

A link, place or mini app shared in a linked chat is drawn as a card (`SharedCard.kt`). Nothing in
a card opens without a tap and nothing is loaded from its address. The server is always shown, and
only its beginning is ever cut. Addresses open in the browser. Before a card opens another app for
the first time, SZ Chat asks and names the app that Android found.

Stickers are drawn without a bubble and move while they are on screen.

## Mesh relay

**Settings → Mesh relay** controls SZ Chat and BitChat forwarding separately. Set the maximum hops, the SZ Chat picture limit and the hourly forwarding budget. BitChat forwarding needs Bluetooth permission already granted to the app. The relay uses short low-power scan windows and can also accept connections from nearby devices. While the app is not on screen it does not scan, except for 12 seconds about every five minutes on a phone without internet. It pauses during calls. It handles eligible encrypted packets that fit the negotiated Bluetooth link. Public messages and plain file transfers are excluded.

## Message notifications

Allow notifications after opening SZ Chat. Build 30 groups direct messages, files and group posts by chat, with up to ten recent entries in a conversation alert. Tap a notification to open its chat. For supported messages, use **Reply** or **Mark as read** without switching away from another app. Group alerts track the last displayed message so a reply or read action leaves later arrivals unread. Group history advances its read position when the newest message is in view and the window has focus.

The system can show names and previews. The app supplies a generic **New message** version when Android hides sensitive content. Use Android’s lock-screen and **Messages** channel settings to control visibility and sound.

## Calls, video and screen sharing

Use the phone button in a friend’s chat to request a direct voice call. A direct
path may take time to connect. When no direct path exists, the call goes over
the internet through a relay, still encrypted end to end. Answering requires
a separate action and microphone permission. The microphone starts only after
the app resumes with permission and both parties accept the call.

Messages, files, friend requests and calls arrive while SZ Chat is closed, after a restart of the phone and after an
update. There is no switch for it. With Android's notifications off for SZ Chat, messages still arrive but nothing is
shown, and calls are not taken. While SZ Chat is open there is no idle service notification.
Away from the app, Android requires the notification **SZ Chat is running**. To hide
it, open **Settings → Notifications and sounds → Connection status** and
turn off only that channel. Incoming calls and active call controls use
separate channels. Change the ringtone, vibration and importance
in Android’s **Incoming calls** channel. Android controls volume and Do
Not Disturb.

- When another app is open, answer or decline in the Android notification.
  With full-screen alerts enabled, an incoming call wakes the locked screen.
  Without full-screen permission the phone can still ring while its display
  stays asleep. Wake the phone and expand the alert to see the buttons.
  The app supplies a redacted public notification for incoming and ongoing calls.
  Android’s lock-screen settings control what is visible. Declining or hanging up
  dismisses the alert. A missed-call alert opens the corresponding chat.
- Android 12 and newer can show the system call style. Older versions and
  devices that reject it use separate Answer and Decline buttons. The active
  call notification has an End call action.
- Under **Settings → Notifications and sounds**, follow any prompt to enable
  notifications or full-screen calls. **Get messages while the phone sleeps** is
  optional and opens Android’s battery permission dialog. It is offered, once above the chats and
  then only here, where Google's push does not work and Android restricts the app's battery use.
- While there is no call, the app waits for the helper's `call_changed` event. With an older helper
  it asks every 0.8 seconds. Where push does not work, an inexact alarm lets the phone run for ten
  seconds about every 12 minutes, so the helper can notice a dead connection.
- From build 36, a call reaches a phone with Google Play services even while it
  sleeps or after Android has stopped the app. The Friends host sends an encrypted
  hint through Google's push service. The hint carries no name, message or audio.
  Google can see that a push was sent and when. The app then connects directly to
  the caller, as before. Messages use the same path. The app includes no Google or Firebase library. Its
  registration follows the approach of the UnifiedPush project's embedded FCM
  distributor.
- From build 37, a call also looks for the other phone on the local network, on
  both sides, without opening **Add friends**. A woken phone can then ring when both share
  a network but the Friends host is slow or out of its reach. Only friends can
  recognise the phone; it does not become visible to other people.
- Without Google Play services, calling needs the live connection, which Android can suspend during
  [Doze](https://developer.android.com/training/monitoring-device-state/doze-standby).
- After a phone restart or update, SZ Chat starts receiving again by itself once the phone is unlocked. Reopen the app after **Force stop** in Android settings, which also blocks pushes, or if Android prevents automatic startup. Network
  loss, manufacturer power restrictions or a stopped listener can prevent
  ringing. The listener never restores microphone consent after process death.

- A shared screen opens automatically during an active direct call when the
  call window is visible, the phone is unlocked and you aren't sharing your
  own screen. Tap **Hide video** to close it and keep talking. It stays hidden
  for this call until you choose **View shared screen**. Incoming camera video
  also opens while the call is visible and the phone is unlocked. It leaves
  your own camera off. **Hide video** keeps that type of video hidden for
  this call until you choose to view it again. If the incoming picture stalls for three seconds,
  **Waiting for video…** replaces the last picture until frames return.
- Tap the incoming picture to hide call controls, labels and your preview.
  Tap again or press Back to restore them. This keeps the call, camera and
  viewing session running. Android's privacy indicators remain visible.
- **Start video** asks Android for camera access if needed. **Flip camera** and
  **Stop video** control your own camera. On supported front cameras, Camera2
  face bounds guide a smooth crop. The crop widens for multiple faces and
  returns to the full frame if faces disappear. This needs no face IDs,
  landmarks or cloud service. Other cameras keep normal framing.
  On constrained connections the GPU preserves detected faces while softening
  their surroundings. The masks fade when detections stop. Without detections
  the camera keeps full luminance detail. On Android 15 or newer, camera
  encoders that advertise [region-of-interest support](https://developer.android.com/reference/android/media/MediaCodecInfo.CodecCapabilities#FEATURE_Roi)
  also receive [temporary quality hints](https://developer.android.com/reference/android/media/MediaCodec#PARAMETER_KEY_QP_OFFSET_RECTS).
  Face geometry stays in memory on this device and never enters call packets.
- Each direction negotiates hardware video separately, preferring AV1, then
  HEVC, then AVC (H.264). A direction without usable hardware can use
  Android’s software AVC codec. With four or more CPU cores and adequate
  memory, the software encoder can use 720p at 24 fps up to 1,600 kbps.
  Under thermal pressure or on less capable devices it falls back to a
  640-pixel long edge at up to 15 fps and 720 kbps. Software screen capture
  uses up to 960 pixels at 10 fps. A failed codec drops out for the current call. Voice
  continues even if there is no compatible video format. Each keyframe carries
  its own configuration. The app uses sized AV1 OBUs and Annex B for HEVC
  and AVC, and rejects frames over 128 KiB or above 1920 × 1080 in either
  orientation.
- **Share screen** requires separate confirmation and Android’s system consent
  dialog each time. The selected app or display may include notifications.
  SZ Chat keeps its own windows protected. Starting a share hides incoming
  video. In a group with participant sharing, you can explicitly choose
  **View** again. Use **Stop sharing** in SZ Chat or the system notification.
  **Text priority** starts on. Change it during sharing and the device
  remembers your choice. At 720 kbps and below the GPU preserves thin
  strokes and strong colored edges while simplifying competing texture.
  The encoder keeps its existing bitrate target. This uses local contrast
  and stroke continuity, without OCR, sharpening or a second video stream.
  The 1,000 kbps tier reduces color slightly. Turning the switch off or
  reaching 1,600 kbps bypasses both color reduction and detail filtering.
  It can bypass filtering under thermal load or on unsupported hardware.
  Frame rate drops below 720 kbps. Direct TCP and recovery probes have
  smaller frame budgets. If the connection gets too weak, SZ Chat pauses
  outgoing video to preserve audio. Your existing choice of camera or shared
  screen resumes with a fresh keyframe when the link recovers. Stop video
  or sharing to withdraw permission at any time.
- After acceptance, audio can continue when you press Home or lock your
  phone. The ongoing call notification has a hangup control. Leaving
  the app stops the camera and hides received video. Screen sharing uses
  Android’s projection service and stops on lock.

### Group calls and Bluetooth

With a compatible Friends helper, the creator of an active group can tap
**Call group** and confirm. The creator’s device mixes audio from encrypted
direct connections. The participant count includes you.

- In a group call with participant sharing, anyone can start their camera
  or share a screen. Tap the publisher name to choose among the available
  cameras and screens. **Automatic** lets the call pick an available stream.
  A sole shared screen opens automatically if no publisher is pinned.
  Tap **View** to see a camera or reopen a hidden screen. Changing the
  publisher or switching between camera and screen clears the old picture.
  Hiding video leaves your own camera or share unchanged.
- **View group video** allows up to four current or new cameras and screens
  to appear during this viewing session. **Auto** expands the only shared
  screen and restores the grid when there are zero or multiple screens.
  **Grid** keeps the tiles visible. Tap a tile's pin button to expand it, or choose **Pin
  video** for participants outside the grid. Pinch and pan on an expanded
  screen, or double-tap to zoom and reset. Pinning or expanding the only
  screen drops the other streams so the presenter can use the available
  bandwidth. Some devices support fewer simultaneous hardware decoders.
  **Hide video**, leaving the foreground, a handover or loss of all feeds
  ends the viewing session. Older calls keep the individual **View** flow.
- Tap **Leave call** to disconnect. If the creator leaves, another
  participant’s device may take over mixing. While reconnecting, the app
  pauses outgoing audio and video. Your mute choice stays in effect.
  Incoming cameras need another **View** after reconnection. If no
  connection is available, the call ends.
- Older group calls keep host-only video and screen sharing. The host’s
  **End call** disconnects everyone. Guests can still leave individually.

The **Bluetooth** label means an authenticated Friends connection
over Bluetooth LE L2CAP. It is independent of your audio output. Support
depends on both devices, radio availability and Nearby devices permission
(location permission on Android 10–11). A call to someone on an older version
that cannot connect ends with a note that they need a newer one.

## Translation

From build 44, and only while the library offers it. **Settings → Translation** is off at first. It shows messages others wrote in your language, in the chats
where you turn on **Translate this chat** (in the chat's info or **Group info**). The library decides what
to translate and writes the request; the app sends it to OpenRouter with your own key and model. The key is
encrypted on this phone by the Android Keystore and isn't in backups. The original is one tap away, and is what gets
quoted, copied, forwarded and searched. `build.sh` turns the library's part on with `SZFRIENDS_TRANSLATE=1`.

## Groups

Choose **New message** → **New group**. Enter a name and invite at least
two friends. Search, select all matches, or use **Selected** to review your
choices. Confirm the invitation list before sending. Groups support text up to
4096 UTF-8 bytes per message. Up to build 43 each person needs their original
device with no linked devices. From build 44 groups are on all devices of each
member once every member's app supports it, and the creator can rename a group
and give it a picture in **Group info**.

- React to a message, edit your own or delete it for everyone once every member's
  app supports it. Choose **Select** to copy or forward several messages.
- With a Friends helper advertising `groups.owner`, the default group has no
  seven-friend limit. Only the creator needs to be friends with each invitee.
  Chat starts as soon as the first invitee joins. The creator’s device
  distributes messages to joined members. Messages queue while the creator is
  offline. New members receive no earlier history.
- The creator can browse members in pages of 500. A search loads the rest.
  Guests see only themselves and the creator in group details. Members see
  who wrote each message. For other guests the chat shows the signed profile
  name and a short group-specific label. **Accepted by creator** acknowledges
  receipt by the creator’s device. Delivery to other members can still be pending.
- Turn on **Direct group** for two to seven invited friends who are all friends
  with one another. Everyone must accept. Members can chat while the creator
  is offline after setup. Existing direct groups keep these rules. Helpers
  without `groups.owner` offer only direct groups.

## Feedback channels

Scan a channel's link and choose **Join** to read the feedback people send and to write to the
others in the channel: text, one photo, and a quote of any item (swipe it, or press and hold).
Your own messages show **Sending…**, **Sent** or **Not sent**, with **Try again**. Drafts are kept.
Somebody who sent feedback isn't in the channel and doesn't see answers to it. Where they left
their contact, the item opens a direct chat with them.

Everybody in the channel can mark an item as done, with a few words such as a version, or as open
again. **Open** beside the channel's name shows only what isn't done.

The feedback button has a window of its own (`FeedbackWindow.kt`), so that it is also there over
menus, dialogs and calls. The picture shows all windows, with names and messages covered. Closing
the form returns to the menu or dialog as it was.

## Verification

### Android clients on one network

`tools/check-lan.py` drives the signed preview through its public Android
UI. Use two or three fresh English Android 15 ARM64 emulators with names starting
with `szlan`, 720 × 1600 displays at 300 dpi, software keyboards, and a
shared emulator Wi-Fi network (`AndroidWifi`). Start them
with `-no-window -no-audio -no-snapshot` on an isolated test network.
It refuses physical devices or AVDs that already have the app installed.
Before installation it checks every IPv4 lease on the selected AVDs,
including secondary addresses. If leases are missing or overlap, it cycles
virtual Wi-Fi on the affected AVDs one at a time. It verifies each device
has a unique address and can ping every peer before installing the app.
If routing still fails, it renews both endpoints once and repeats every ping.
A second failure stops the check before installation.
It installs the preview, enables the software keyboard, sets a 30-minute
screen timeout, grants Nearby and notification permissions, creates test
identities and makes each briefly discoverable. The microphone prompt
is exercised from the call UI. Dispose of the test AVDs afterwards.

With the two test AVDs on ports 5622 and 5624, run

```sh
python3 tools/check-lan.py emulator-5622 emulator-5624
```

It pairs via Nearby, calls immediately after acceptance, checks the route
label, reciprocal Wi-Fi UDP sockets and advancing capture and playback
frame counters, then mutes, unmutes and hangs up. It sends 16 consecutive
messages and checks their order, latest bubble bounds, focus, keyboard,
delivery and the unsent next draft. The receiving client for the next
call visits Home and resumes before the reverse call. ADB only drives
the UI and reads diagnostics. No call or message uses ADB port forwarding.
Pass a third disposable serial as the last argument to create a group
after fresh Nearby pairing, accept both invitations, send a group message,
start a three-way call and verify ongoing audio after the host leaves.

For two-way rate adaptation, boot both disposable AVDs with
`-no-audio -camera-front emulated -camera-back emulated -gpu host` and
a userdebug image with `tc`, `netem` and `u32`. Software rendering on both
AVDs can starve the audio and video threads even on an idle network.
Frame diagnostics are compiled out of the signed preview. Use the debug
build for video checks. Leave the two peer chats open after pairing.

```sh
./build.sh :assembleDebug
python3 tools/check-lan.py --video-metrics emulator-5622 emulator-5624
adb -s emulator-5622 root
adb -s emulator-5624 root
python3 tools/check-adaptation.py emulator-5622 emulator-5624
```

The script compares the installed APK hashes, starts one call with both
cameras, and applies each bandwidth, delay, jitter and loss profile to
peer traffic in both directions. It reads Android audio frame progress,
rendered video counters and queue statistics. It removes the temporary
queues and hangs up even if a phase fails. The final ten seconds
of clean and restored service must show sustained 720p transmission and
at least 18 rendered frames per second on each receiver. Use an otherwise
idle host with four or more cores assigned to each AVD. Add
`--asymmetric` before the serials for an extra low-uplink phase. In a
separate call, use `--steady` to isolate the effect of rate caps at
128, 384 and 1,500 kbps without added loss or jitter. Queue overflow can
still drop packets if the sender overshoots the cap.
The counters measure delivery. Sound quality, hardware codecs and actual
Bluetooth performance require separate checks.

For group video tests, use the same debug build on three fresh AVDs with emulated cameras
(`-camera-front emulated -camera-back emulated`) and a unique Wi-Fi
address on each. The test shares a disposable AVD’s entire display, switches
to the launcher and checks that the viewer renders the remote screen.
It also tests two guest cameras, pinning one, automatic screen focus,
a mixed camera and screen grid, returning to camera and host departure.

```sh
python3 tools/check-lan.py --gallery emulator-5672 emulator-5676 emulator-5674
```
Run the same command with `--auto-screen` instead of `--gallery` on fresh
AVDs to check the initial viewing behavior. A guest shares the screen.
The sender toggles Text priority during the same projection. Both other
participants must render it without touching View. The host hides call
controls, checks fresh frames, then restores controls with a tap and Back.
One viewer hides
the presentation and the other must close it when the guest stops.

The guests are friends with the creator, but have no direct friendship
with each other. The test reads fresh remote texture counts from
`SZChat.Calls` and checks the Android audio frame counters after handoff.
These checks do not assess audible quality or verify pixel content.

### Background and locked calls

Use a new pair of silent Android 15 ARM64 `szlan*` emulators with
the same display and Wi-Fi settings. On the receiver, set a disposable PIN,
enable instant lock with the power button and leave it unlocked.
Keep the default ringtone, grant full-screen notifications if necessary
and disable host sound with `-no-audio`. Run the following on fresh AVDs.

```sh
python3 tools/check-ringing.py emulator-5642 emulator-5644
```

The [test](tools/check-ringing.py) waits beyond the Friends helper’s normal
20-second suspension delay. It checks Android’s ringtone owner, absence
of capture before Answer, both notification buttons, secure screen wake,
caller cancellation, decline, direct UDP, two-way audio frame counters,
release of the microphone and keyguard restoration. It never enters a PIN.
Virtual audio cannot measure speech quality, loudness or physical vibration.

### Offline instrumentation

Local tests cover parsing, idempotency, file staging, action handling,
reply and forwarding rules, private draft restoration, group restrictions,
voice consent, video framing, display consent, solar thresholds and route snapshots. The instrumentation APK exercises the actual
Friends JNI startup and isolated mode, external file handoff and public-download refusal, notification
redaction, encrypted state, real theme navigation and six accessible route variants using synthetic route data.
It checks native idle call polling and the groups subscription offline. Call and group
controls use test sessions, including a 1,200-contact picker and both group
invitation modes. Nearby fixtures exercise visibility, invitations, comparison,
withdrawal, acceptance, decline and chat navigation with synthetic data.
They never turn on real discovery or advertise a profile. A generated H.264 color-bar frame tests the decoder after
View, including hiding and changing sources. A separate synthetic hardware
loopback (`runCodecLoopbackTest`) tests available MediaCodec surfaces and
production frame packing. On one phone, HEVC and AVC encoded and rendered
successfully and the AV1 decoder rendered generated keys. AV1 encoding remains
untested on hardware. These tests never place a call, request camera access or
capture a display. Two-device audio, camera capture, screen sharing and
end-to-end video still need hardware checks.
It requires a disposable ARM64 emulator with airplane mode enabled, Wi-Fi
off and notifications granted to the test app. Run with only that emulator
selected via ANDROID_SERIAL.

```sh
adb install -r build/outputs/apk/debug/SZMessenger-debug.apk
adb install -r build/outputs/apk/androidTest/debug/SZMessenger-debug-androidTest.apk
adb shell pm grant app.shenzhen.messenger android.permission.POST_NOTIFICATIONS
adb shell am instrument -w app.shenzhen.messenger.test/org.telegram.friends.RoutePreviewTest
adb shell settings put secure show_ime_with_hard_keyboard 1
adb shell am instrument -w -e composer true app.shenzhen.messenger.test/org.telegram.friends.RoutePreviewTest
```

Wait for the launcher to finish starting before running instrumentation. If the runner reports a resumed activity with no focus and cannot find Settings or Search, check `adb shell dumpsys window | grep mCurrentFocus`. A system error dialog can own that window even when the SZ Chat activity is resumed. Resolve the emulator error and repeat the affected test. Check the result text for exceptions even when ADB exits successfully.

For focused tests, add one of the following flags after `-w` on the disposable emulator.

- `-e folders true` requires a fresh profile on a disposable emulator. It tests the native folder and settings APIs with a simulated model reply, single-use approval, Undo, agent switching, access grants and revocation, mixed direct/group selection and the long-press inbox toolbar. It makes no OpenRouter request.
- `-e search true` checks the embedded search API and pagination with fixture history.
- `-e info true` checks message and file Info, final-link labels, filtering of hostile legacy data and marking a group read only at its newest message.
- `-e mesh true` uses fake links and the real helper. Leave Nearby devices permission ungranted for this test. For the GATT path, use the separate [three-emulator relay check](tools/ble-relay/README.md). Neither check measures physical radio performance.
- `-e wake true` checks listener settings and Android notification history through the plugin. Use `tools/check-ringing.py` separately on the paired test emulators for the upgrade broadcast and incoming calls.

The composer mode delays both group send responses and message snapshots.
It verifies immediate touch-up submission, canceled gestures, duplicate
taps, draft preservation, IME visibility and scrolling as the editor grows.

Manual checks on an isolated Android 15 emulator used a synthetic friend
record. They covered the profile, chat list, message and file queuing,
history after restart, search and the system file picker. These checks did
not establish cross-device delivery, hostile-network behavior or public
relay reachability.

## Scope

This target does not yet reuse the full DialogsActivity and ChatActivity
or implement all Telegram features. Channels, bots, Telegram
accounts and history, and other Telegram-hosted services are not available.
The controls shown reflect features the current Friends core can provide.
