# SZ Chat Desktop

This target uses Qt 6 Widgets and the Shenzhen Friends protocol. It lives beside the upstream Telegram Desktop target in this checkout. `Telegram.cmake` builds selected upstream UI utilities, slide animation code and visual resources. The SZ Chat target excludes Telegram account, MTProto and data-center code. It needs no Telegram credentials. The original target remains available with its own prerequisites.

## Build

Keep `desktop`, `ios` and `stack` beside one another in the SZ Messenger directory. The helper links the Rust workspace under `../stack/apps/pdf/portable/friends/core-rs`, including its patched iroh and noq-proto crates. The normal build can fetch missing Cargo dependencies. For a fully cached build set `CARGO_NET_OFFLINE=true`.

Install a C++20 compiler, CMake 3.25 or later, Ninja, Python 3.9 or later, a current stable Rust toolchain with Cargo and Qt 6.5 or later. Qt needs Widgets, Network, SVG and its platform plugin. Put `qmake6` or Qt 6 `qmake` on PATH. On macOS install the Swift and C++ toolchains with the macOS 14 or newer SDK, Qt's `macdeployqt` and the SVG module. On Linux use Qt development packages, a C toolchain and the desktop’s Qt platform plugins. The IPC tests on both macOS and Linux also need pkg-config and Qt’s moc tool. On Homebrew, pkgconf supplies the pkg-config command. The supported desktop code paths are macOS and Linux.

From the root of this desktop checkout run

```sh
./SZChat/build.sh
```

- On macOS the resulting `out/szchat/SZ Chat.app` includes the helper, Qt frameworks, plugins and dependent libraries. The current Apple Silicon package requires macOS 26 because of its Qt SVG framework. It uses Developer ID Application signing with the hardened runtime and Apple’s secure timestamp, so packaging needs a network connection. The build is not notarized; [the release script](../../updates/README.md) does that.
- The normal Mac build requires a valid Developer ID Application identity in the keychain. With multiple identities, run `security find-identity -v -p codesigning` and set `SZCHAT_SIGN_IDENTITY` to the desired certificate’s SHA-1 fingerprint. The app and helper must retain their respective signing requirements across builds. Packaging compares both with the last output and the copy in Applications. Only the isolated test build uses ad hoc signing. That build alone may load libraries without a team signature, because macOS would otherwise refuse its own Qt. The app’s entitlements are the microphone and the camera, in `SZChat.entitlements`; the helper has none.
- On Linux keep `out/szchat/szchat` and `out/szchat/szchat-helper` together. The executable uses installed Qt libraries and plugins.
- For IDE builds configure the checkout with `-DSZCHAT_DESKTOP=ON`. The `SZChat` target compiles the app, and the default build places the helper beside it. The macOS native development bundle lives under `native/`. The build script deploys its dependencies into the final bundle.

## Folders and assistants

Choose **Folders** to name a folder, tick direct chats or groups and save. A chat in a folder no longer shows in the main list. It can be in more than one folder. Deleting a folder keeps its chats, and those in no other folder go back to the main list. Right-click a chat to add it to a folder or remove it. A folder can hold other folders: right-click one and choose **New folder inside…** or **Move to folder…**. An open folder shows its folders on top and below them only its own chats; its row in the list counts the chats of all of them. Deleting a folder moves the folders in it one level up, and **Undo** brings it back as it was.

Drag a pinned chat or folder up or down to change the order. Folders inside an open folder can be dragged as well. To do something with several chats at once, right-click one and choose **Select**, or Command-click it, then click the others: add them to a folder, pin, mute, mark as read, archive or delete. Several folders can be pinned or deleted together.

Chats and groups are in one list, the newest first. A folder is a row in it, with the newest message and the unread count of its chats, and moves with them. Scan an app's QR code to connect it. It then has its own tab above the list with all its chats, and the tab goes when you unlink the app. Its chats can also go in any folder, where the app's icon marks them. A folder whose chats are all from one linked app stands in that app’s tab, together with the folders in it (`tabOf` in `ChatFolders.cpp`). Every other folder is in **Chats**. With a library that has `chat.folders.tabs` a folder stays in the tab it was made in, and **Move to folder…** also offers **Chats** and the tabs. **New folder** in a tab offers only that app’s chats. The sign on a tab shows whether messages come in. Click it, or the line above the chats, to read more (`ChatLink.cpp`). They open in the same page as any chat, and searching the chats finds them too. A control for something the app can't do, such as reactions, is not there. Friend requests from a linked app are in **Add friends** with the others. An agent may read linked chats only once you say so.

## Messages and files

Right-click a message to reply, copy, forward, select, save or share. Escape ends a selection. Drop files on a chat or paste them, a copied picture too. The microphone beside the message box records a voice message, up to ten minutes. **Cancel** drops it, the arrow sends it. Pause shows the recording in place of the message box: play it, cut it at both ends, continue or delete it. Leaving the chat, a call or quitting keeps it there, and it is never sent by itself. It waits as uncompressed sound, so that it can be cut and continued without a gap, and goes out as AAC in `Voice-….m4a`, the name by which every app knows a voice message. In the chat a voice message has its waveform: click it to jump, and change the speed to 1.5× or 2× while it plays. Received files are saved in the Downloads folder. macOS asks once whether SZ Chat may use it. Until then, or after a no, they stay in SZ Chat and **Save as…** copies them out. Files received up to build 39 are in `SZChat/Friends/Downloads` under Application Support. Pasted pictures and recordings are kept in `SZChat/Outgoing` under Application Support for 30 days. Unsent messages are kept in `SZChat/Drafts`. Received pictures show in the chat. Stickers show without a bubble. Animated GIF stickers move, unless **Reduce motion** is on in System Settings. Animated WebP stickers show their first picture. Other files open with their usual app when the kind is known to be safe. **Save as…** keeps a copy of any file.

Right-click a chat to pin it, mute it, archive it, put it in a folder or delete it. Archived chats show under **Archived chats** above the others, also when a new message arrives, and a search finds them. Pins, the archive, and mutes of chats that aren't linked, stay on this computer.

The **Scan QR code** button beside the chat search reads a code from the camera, a chosen, pasted or dropped picture. A connection code links an app after you confirm, a Friends ID fills in **Add a friend**, and a web address is shown in full before you open or copy it. The code formats are in `../plugins/PROTOCOL.md`.

**Assistant** opens a conversation with an agent. Choose one or create one, with its name, its model and what it can read. Reading starts with nothing. What you allow holds until you change it, and stands above the message box. The paper clip attaches chats to the next message only. The conversation goes along with every question, as much of it as the model takes, and is still there after a restart. **Agent settings → Clear assistant chat** empties it. What you write goes to OpenRouter and the company that runs the model, which may charge for it.

One OpenRouter key serves the assistant, translations and generated pictures. It is in the system’s store for passwords (`ChatSecret.h`). Conversations are in `SZChat/Assistant`, one encrypted file for each agent (`ChatAssistantTalk.cpp`).

An agent can search and read the chats you allow, sort chats into folders, pin, mute, archive and change settings. It can also write, change, forward and delete messages, read public web pages, and change the pictures of folders, groups and yourself (`ChatAgentMessages.cpp`, `ChatAgentWeb.cpp`, `ChatAgentPictures.cpp`). Generating a picture names its price first. Whatever goes to other people asks first, in a linked app each time. Most other changes have their own **Undo** in the conversation until you quit. What can’t be undone, such as marking chats as read, asks first. The app runs these tools itself (`ChatAgent*.cpp`, described to the model in `assistant-tools.json`), and names of chats an agent may not read stay out of what it is sent. **Folders → Undo assistant changes** restores reversible folder and relay edits across agents while preserving later manual edits. Undo cannot retract provider requests or calls.

## Your devices

A new Mac offers **Use my existing profile…** under the ways to start a chat. Type the Friends ID from the other device, choose **Approve** there and enter the code it shows. A Mac that already has a profile offers the same in **My profile → Devices**. It first says what is deleted from this Mac and does nothing without a yes. A Mac whose profile is also on another device doesn’t offer it.

**My profile → Devices** also lists the devices of the profile, renames this one, removes another, and approves or declines a device that wants to join. A file that is only on another device has **Download here** in its chat and then arrives in Downloads. **Copy all here** brings files that are only on another device to this Mac. They stay with their chats and are not put in Downloads. The question before removing a device offers to copy its files first. A request stands above the chats until it is answered. `ChatDevices.cpp` has both pages.

## Feedback

The speech bubble beside the appearance button, in the message search, in a call, and above every dialog, menu and full-screen picture takes a picture of SZ Chat’s own window with everything that is open, and opens the feedback sheet. What was open and typed is still there afterwards. Only the Mac’s own panels, such as the file chooser, have no button. It never records the screen. **My profile → Settings** can hide the button and also opens the sheet.

With **Hide messages and names** on, `ChatHide.cpp` paints over everything except the app’s own texts, times and counts. A text stays visible only if it came out of `tr()` word for word, and a view only if its type is listed there, so a new view is hidden until someone lists it. Views that paint names or messages themselves implement `ChatHide::Personal`.

Whoever has the reader code of a feedback channel can scan it to have the channel among the chats. It works like any other chat (mute, folders, search, edit, delete for everyone) with text and pictures. Below feedback stands where it came from. Where the reader code allows it, right-click a message to mark it as done, with a note if you like. **Open** in the header hides what is done. The contract is `../feedback/PROTOCOL.md`.

## Mac updates

Open My profile and choose Check for updates. New build hints from Friends trigger a signed release check on GitHub. The Mac app follows the release tag and downloads the ZIP from that release. If GitHub is blocked or unavailable, the app can check the two built-in Friends mirrors and resume the same signed build there. It refuses redirects from mirrors. On launch and every minute it checks whether 24 hours have elapsed since the last successful check. Missed checks run when the Mac wakes. Downloads continue in the background while the app is open. A failed download can reuse complete 4 MiB ranges.

Choose Restart to update to install. An active call or pending draft blocks the restart. The updater checks the P-256 signature on the release metadata, package size, SHA-256, increasing build number and macOS compatibility. It verifies the candidate app and helper against their respective installed signing requirements. The app needs a writable installation directory for the atomic swap. If the new executable fails to start or exits within three seconds, SZ Chat attempts to restore the previous app. The isolated test client and Linux builds omit this updater.

Run `python3 -B SZChat/tests/update.py` from the desktop checkout with the adjacent `updates/` release tools and a Developer ID Application identity. The GitHub loopback emulator test uses a temporary release key and disposable signed executables. It exercises a push ahead of the daily deadline, an interrupted transfer, resumption, tamper rejection, failed launch rollback and installation. The test never launches the installed app. It dates from before the Mac fetched updates in pieces, and its list of expected requests has not been brought up to date, so expect it to fail there.

## Connection indicators

Chat rows and the open chat show each live path reported by Friends. Icons are grey while idle. File traffic lights up the corresponding icon in green for LAN, teal for peer-to-peer Wi-Fi, purple for direct internet, amber for Bluetooth and blue for relay. A shield marks a VPN. Nearby sightings can add grey icons before a session starts. Hover for details. A connection from the Mac to a relay alone says nothing about a particular contact’s route.

After moving from an ad hoc build, macOS can ask for Bluetooth access once more. If access is denied, open **Add friends** and use its System Settings button. Discovery retries when you return. Granting access leaves the five-minute public profile visibility control unchanged.

## Profiles and privacy

The app starts its own helper on demand. The helper checks the connecting process against its parent PID and user. The client checks the helper executable and socket and verifies the helper PID and user. The app uses its own identity, separate from other desktop Friends clients. Only one running copy can use that profile. If the helper stops, the app starts it again after 1, 2, 5, 15 and then every 30 seconds. Unsent drafts stay in memory and return when the same profile is back.

Profiles are kept under `~/Library/Application Support/SZChat/Friends` on macOS and `$XDG_DATA_HOME/SZChat/Friends` on Linux, normally `~/.local/share/SZChat/Friends`. The development helper uses private directories and mode 0600 files for identity keys. They have no additional Keychain or Secret Service wrapping. Local history and downloaded files rely on filesystem protection. Use encrypted storage. The macOS app receives message notifications from its own private helper and handles calls in the same notification center. By default, native alerts contain names, message previews and chat avatars. Use the macOS Show Previews setting to hide details while locked. The normal build can contact Friends infrastructure and discover devices. Quitting ends the dedicated service after the last connection leaves.

SZ Chat previews received JPEG and PNG images up to 12 MiB and 16 megapixels, with each edge at most 8,192 pixels. UTF-8 TXT previews allow up to 512 KiB. Previews stay inside the app and only open files in the person’s Downloads folder or in the profile’s own received files. Other formats have no desktop preview.

## Mesh relay

Open **My profile → Settings → Mesh relay** to choose whether to forward SZ Friends or BitChat traffic and set the hop count, photo size and hourly data limits. Set photo size to **Off** to skip SZ Friends pictures. BitChat uses Bluetooth only after macOS permission has been granted. It forwards eligible encrypted packet types through the shared relay policy. Public messages are excluded.

Right-click a direct or group message and choose **Info** to see its recorded route and hop count. A forwarded group post shows the final link used by this device. Missing or invalid hop counts appear as **Unknown**. Debug mode starts off; node identities and addresses are not saved or shared by diagnostics.

## Search

Click the picture of a chat in the list to see who it is: a person's profile, a group with its members, a folder's settings or a channel. A click on the rest of the row opens the chat. A friend's page (`ChatFriend.cpp`) also shows whether you compared codes, whether their files are accepted automatically and whether the chat is translated, asks about a changed key, and has Delete chat history, Remove and Block. The library decides which of these there are and what they say.

A group takes photos, files and voice messages like any other chat, as soon as everyone in it has a version that shows them; until then the group says who is missing. **Group details** has **Add people…** and **Leave group**; the creator removes somebody by clicking their name there, and ends the group for everyone instead of leaving it. All of these, their questions and the lines such as "Leo left" come from the library (`groups.files` and `groups.members` in its protocol).

Type @ in a group to choose a member.

The creator of a group can change its name and picture: open the group, choose **Group details**, then **Rename group** or click the picture. Everyone can do the same with their own folders. A picture is a photo, one of 48 icons in eight colors, or one that a model makes from a description. The last needs an OpenRouter key, the same as for translations. Only the description is sent, one request for each click, and OpenRouter is asked to use companies that keep nothing. The icon or photo goes out as an ordinary picture of 256 by 256 pixels.

Open your profile and choose **Translation** to read messages from others in your language. It is off at first. On macOS 26 and later, **This Mac** translates on the device; a language that isn't on the Mac yet has a line under the message to download it. No language is downloaded without a yes. **Languages** beside it (`ChatLanguages.cpp`) lists what this Mac has for translating and for writing down voice messages. Apple gives no sizes, and only macOS itself can remove a language for translation. With **OpenRouter** you choose the model and enter your own key, which stays in this Mac's keychain until you choose **Forget key**. Right-click a message and choose **Translate** for that message alone, or select several first. Above a chat in another language a bar offers to translate all of it, or only what comes from then on; its menu changes the language, stops offering one, or hides the bar in that chat (`ChatTranslateChat.cpp`). **Translate all chats** in the settings does it everywhere. Nothing is sent to OpenRouter before you say yes. The line under a translated message shows the original again.

**Contacts** above the chat list (`ChatContacts.cpp`) has everyone you can write to, by letter, with a tab for each linked app. For a linked app these are the people you have a chat with. Chinese names are sorted as they are spoken (`ChatNames.mm`).

Press Cmd+F in a direct chat or group to search local history. In Chats, press Cmd+K, type a query and press Return to search across chats. Use Return or the arrow keys to move between results. Escape closes the results. Choose **Return to latest** after opening an older message. Direct chat search also covers file names.

After the offline build below, run the following commands from `desktop` to check search, mesh settings and packet admission. They use three disposable profiles, offscreen Qt and a simulated Bluetooth source. No phone is required.

```sh
cmake --build out/szchat-local --target QtDeviceChats
CARGO_TARGET_DIR="$PWD/out/szchat-device" cargo build --locked --manifest-path SZChat/tests/device/Cargo.toml --config ../stack/apps/pdf/portable/friends/core-rs/phone.toml
cp out/szchat-local/QtDeviceChats out/szchat-device/debug/
python3 -B SZChat/tests/device/history.py
```

## Notifications on macOS

Open **My profile** and select the bell to change message notifications, names and photos, text previews, message and call sounds, and the Dock badge. The badge counts unread chats. Hiding names also hides message content and disables inline replies. Answer and Decline remain available on private call alerts.

While SZ Chat is running, direct messages and group posts arrive in Notification Center. Select a banner to open the chat, reply inline, or choose **Mark as Read**. Messages in the chat you are reading stay quiet. Closing the window or minimizing it allows notifications again. A reply that can’t be sent moves to that chat’s draft. The system controls permissions, previews, Focus and sound. Dismissing a call alert leaves the invitation available in the app.

## Calls on macOS

Open a private chat and select the phone. Both people need SZ Chat running and online. The microphone starts after acceptance. The call uses Opus. It takes the best connection there is: the local network, Bluetooth, the internet, or a relay server when nothing else works. If your friend's version is too old to take the call over the connection there is, the app says so. Linux calls are disabled. Every call with a friend is a line in the chat with its time. One that came while SZ Chat was closed appears there, with a notification, once it is open again.

- Allow notifications when macOS asks. Incoming alerts show the caller or group name unless you hide names. Answer and Decline work directly from the notification. Clicking the banner only opens the call panel. macOS controls the sound, visual alerts and Focus restrictions. Check **System Settings → Notifications → SZ Chat** if you miss alerts.
- Clicking the red close button ends the current call. SZ Chat stays running for the next call. Click the Dock icon or an incoming call notification to reopen it. You can also **Answer** or **Decline** in the app. Use **Quit SZ Chat** to stop receiving calls.
- Start video asks for camera access. After you answer a one-to-one call, incoming video opens in the visible call window without taking keyboard focus. It never starts your camera. Hide keeps it closed for the rest of that call unless you select View again.
- Share screen opens the system picker after confirmation. Choose a window to limit exposure. A full display can include private chats and notifications. System audio stays off.
- **Text priority** defaults to on and can be changed before or during sharing. SZ Chat remembers it on this Mac. With limited bandwidth, a local Core Image mask keeps detail around text-like strokes and reduces background texture. There is no sharpening, OCR or explicit per-region encoder budget. At high rates the mask is bypassed.
- **Hide controls** expands incoming video or a presentation within the call window. Click the video or press Escape to restore the controls. In a grid, clicking a tile still pins it. Hiding the controls keeps your microphone and camera in their current state.
- Minimizing preserves audio, mute state and confirmed sharing. It stops the camera and remote viewing.
- The Mac and iOS targets share their VideoToolbox code. The Mac checks HEVC and H.264 encoding and decoding. It also offers AV1 decoding on supported hardware.

The creator opens an active group and selects the phone button to invite joined members. Guests see the group and creator before answering. In an updated call, everyone can use Camera or Share Screen. Several people can present at once. Select **View group video** to watch up to four remote feeds, including new cameras and shared screens in this call. Click a tile to focus on that person at higher quality when bandwidth permits. The menu lists everyone presenting. A single shared screen opens automatically. If you selected View group video, Automatic returns to the grid when the presentation ends or a second screen appears. Otherwise cameras stay closed. Choose Grid to keep seeing everyone, then Automatic to follow presentations again. Hide, minimize or reconnect to end viewing. On calls without gallery support each new camera needs a separate View action.

Choose Leave to exit. A remaining participant can take over audio mixing automatically when the current mixer leaves or disconnects. Mixed transport means this Mac has a separate direct connection to each participant and can access their media. A warning appears if some connections are unprepared. Continuation needs at least two compatible people with a working direct path. Older calls allow only the creator to present and end when the creator leaves.

Run `./SZChat/tests/bluetooth-video.sh` to exercise the Bluetooth bitrate ladder, per-frame byte limits, pause and resume with synthetic video and the native HEVC and AVC codecs. This tests encoding and decoding locally without opening a Bluetooth link.

Run `./SZChat/tests/detail.sh` for the synthetic Apple codec detail check. It uses generated textures and screen strokes, without starting a camera or microphone.

## Offline checks

Use an isolated build for testing. It has a different application ID on macOS, a separate `SZChat-Local/Friends` profile under Qt's test root and a helper built without Internet transport and running with test-only discovery adapters. The helper refuses the other build's profile. Only the local build includes the separate synthetic UI probe.

```sh
SZCHAT_LOCAL_ONLY=1 ./SZChat/build.sh
python3 SZChat/tests/local-helper.py out/szchat-local/szchat-helper
./SZChat/tests/run-ipc.sh
./SZChat/tests/run-ipc.sh --local
./out/szchat-local/SZChatUiProbe
cmake --build out/szchat-local --target SZChatRouteIndicators
./out/szchat-local/SZChatRouteIndicators
QT_SCALE_FACTOR=2 ./out/szchat-local/SZChatRouteIndicators
python3 SZChat/tests/signing.py
```

The helper test uses a temporary profile and Unix socket. It checks permission modes, connection rejection for a separate process, account isolation, subscriptions and shutdown. The Qt tests exercise malformed input, peer checks and restarting a real local helper. The offscreen UI probe uses synthetic contacts and a separate test client. Neither mode installs or launches the normal app while building. The offscreen SZChatWindowCalls fixture verifies that invitations survive polling with the window closed or minimized, reopen correctly and clear on acceptance, decline, remote cancellation or disconnect. It leaves macOS notification permission and audio untouched.

### Silent phone regression

Run `./SZChat/tests/media.sh` on macOS for generated images, codec fallback, consent, mute and teardown. With the full workspace, the device suite also needs the Android 0.5 preview APK installed, matching compiled Kotlin preview classes, Android SDK 36, NDK, a JDK, cargo-ndk, the aarch64-linux-android Rust target and a physical ARM64 Android test phone on the same private Wi-Fi. Select one phone with `ANDROID_SERIAL`, then run `./SZChat/tests/device/run.sh`.

The suite runs the Qt chat window offscreen and the call engine with generated inputs. It loads the installed APK’s draft, group, call and codec classes in a separate Android process. Both use test builds of the Friends service without Internet transport. ADB stages temporary accounts, transfers a private discovery record and controls the test. Friends data travels over the LAN. The scripts remove the temporary phone directory after the check. They do not launch the phone activity, use the existing account, record the desktop, play audio or access the microphone or camera.

The suite bypasses initial pairing, system discovery and permission prompts. It does not measure acoustic quality or full glass-to-glass latency. The native macOS discovery callbacks have separate Rust regression tests.

### Answered calls on physical devices

With permission to use both microphones, set ANDROID_SERIAL to the phone and run
`python3 SZChat/tests/device/check-answered.py` from the desktop repository.
Use the installed apps with an existing friendship on both devices. Call from
the Mac, answer on Android and check the active controls on both devices.
Stay connected for at least six seconds, end the call and verify both clients
return to idle. Run the script again and reverse the direction. The script
reads audio counters and, in video mode, display counters. A ring, cancelled call, short connection,
voice processor fallback or missing playback writes fail this check.
Use separate listening and video checks before making claims about those.

For low-volume checks the Mac launch argument `--quiet-mic` divides outgoing
PCM samples by 256 after microphone processing. It only affects that launch.
Quit and reopen normally to restore full microphone level.

For camera checks, run the same script with `--video cameras`. Start both
cameras and check that the Mac shows the incoming camera without a click. Keep the two
feeds active together for at least ten seconds and end while both are live.
For sharing, run separate calls with `--video mac-screen` and
`--video phone-screen`. Share a moving test window. Keep the receiving Mac call window visible and
verify that the presentation opens without a click. The check requires multiple remote paint or
texture updates over time. It rejects a single image followed by a stall.
Keep each run under 90 seconds. Use separate checks for group layout.
