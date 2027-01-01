# SZ Chat

**A private messenger that connects your devices directly, and brings your other chat apps into the same place.**

Chats, groups, files, voice and video calls on Android, iPhone, Mac and Windows. Messages take the shortest way there is: the same network, a direct internet connection or Bluetooth. A server carries them only when nothing else works, and it can’t read them.

[**Download**](https://github.com/casimir-engineering/sz-chat/releases/latest) · [How it works](#how-it-works) · [Connect another app](#connect-another-app) · [Build it](#build-from-source) · [User guide](docs/guide.md)

![SZ Chat on a Mac: a group chat with a photo, reactions and a quoted reply](docs/images/mac-group.jpg)

<table>
<tr>
<td width="25%"><img src="docs/images/phone-chats.jpg" alt="The chat list, on the tab of a connected app"></td>
<td width="25%"><img src="docs/images/phone-group.jpg" alt="A group chat with a photo, reactions and a link"></td>
<td width="25%"><img src="docs/images/phone-folder.jpg" alt="Choosing chats for a new folder"></td>
<td width="25%"><img src="docs/images/phone-connect.jpg" alt="The question before an app is connected"></td>
</tr>
<tr>
<td align="center">A connected app gets its own tab</td>
<td align="center">Its groups work like any other</td>
<td align="center">Mix chats from anywhere in a folder</td>
<td align="center">One code connects an app</td>
</tr>
</table>

<sub>The people, the chats and the app “Harbor” in these pictures are made up.</sub>

## Download

| | Needs | File |
|---|---|---|
| **Android** | Android 10 or newer, ARM64 | [`SZChat-android-arm64.apk`](https://github.com/casimir-engineering/sz-chat/releases/latest) |
| **Mac** | macOS 26 or newer, Apple silicon | [`SZChat-macos-arm64.zip`](https://github.com/casimir-engineering/sz-chat/releases/latest) |
| **Windows** | Windows 10 (1809) or 11, 64-bit Intel or AMD | [`SZChat-windows-x64.exe`](https://github.com/casimir-engineering/sz-chat/releases/latest), see [the steps](docs/guide.md#windows) |
| **Linux** | 64-bit Intel or AMD, Ubuntu 22.04 or compatible | [Latest release](https://github.com/casimir-engineering/sz-chat/releases/latest). If `SZChat-linux-x64.AppImage` is listed, download it and make it executable. [AppImage launch instructions](https://docs.appimage.org/user-guide/run-appimages.html) |
| **iPhone** | iOS 17 or newer | Only on iPhones registered with us, or [build it yourself](ios/Friends/README.md) |

SZ Chat finds its own updates on Android, Mac, Windows and iPhone. Install Linux preview updates manually. You need no phone number and no email address: you get a Friends ID made of words, and friends add you by that ID, by a QR code or when you’re nearby.

> [!WARNING]
> This is a preview. Nobody independent has checked its security yet, so don’t rely on it for anything that could put you at risk.

## What you can do

- **Chat:** replies, reactions, edits, delete for everyone, voice messages you can read as text, photos, files, stickers, folders and search.
- **Call:** voice and video, with screen sharing. On Windows, calls have no video yet.
- **Use all your devices:** one profile on phone and computer, with the same chats, folders and read marks.
- **Translate** single messages or whole chats, and **copy text or QR codes** out of photos.
- **Ask the assistant** to search, summarize or sort your chats. It uses your own OpenRouter key and sees only the chats you choose.
- **Bring in other apps** with a [connector](#connect-another-app).

The [user guide](docs/guide.md) covers each of these, and what is still missing on which device.

## How it works

Every app contains the same core, written in Rust: [Friends](stack/apps/pdf/portable/friends/core-rs/README.md). It holds the keys, the message store and all connections. The Android, iPhone and desktop apps only draw what it tells them.

### The shortest way wins

```mermaid
flowchart LR
    A["Your phone"]
    B["Your friend’s phone"]
    A --- N1(["1. Same network"]) --- B
    A --- N2(["2. Direct over the internet"]) --- B
    A --- N3(["3. Bluetooth"]) --- B
    A -.- N4(["4. Relay, if nothing else works"]) -.- B
    A -.- N5(["Mailbox, while your friend is away"]) -.- B
```

- **One connection, many paths.** On networks, Friends uses QUIC through [iroh](https://github.com/n0-computer/iroh) 1.6. Both sides try each other’s known addresses at once and open a way through home routers. A connection can move from Wi-Fi to mobile data without starting over.
- **The relay is on standby.** It stays connected beside the direct paths but carries nothing. It takes over once every direct path has stopped answering, and hands back as soon as one answers again. If the relay is all there is, a short text first waits up to two seconds for a direct path. Calls never wait.
- **Without internet,** two devices near each other use Bluetooth for messages, files and calls (not on Windows yet). A friend you both have can pass on a sealed message without being able to read it.
- **When your friend is away,** the message waits, encrypted, in a mailbox on our server. A push tells their phone to fetch it.

### Encryption

| What | How |
|---|---|
| Live connections | [Noise](https://noiseprotocol.org) `IK` between friends and `XX` at first contact, with X25519, ChaCha20-Poly1305 or AES-256-GCM, and BLAKE2b |
| Messages waiting in the mailbox | [HPKE](https://www.rfc-editor.org/rfc/rfc9180.html) with X-Wing, which combines X25519 with the post-quantum ML-KEM-768. [Format](stack/apps/pdf/portable/friends/core-rs/crates/szfriends-mailbox-crypto/README.md) |
| Who you are | An Ed25519 key made on your device. You can compare a code with a friend to be sure it’s them |
| Your devices | Each has its own key. Devices are added and removed in a signed chain that your friends’ apps check, so our server can’t slip one in |

What this doesn’t do: our server still sees which devices exchange data, when and how much. Mailbox messages have no forward secrecy, so someone who gets hold of a device’s key can open those they copied earlier. In a group, the device of the person who made it passes the messages on and can read them.

### Several devices, no master copy

Your devices sync directly with each other. Every change is a signed event, and the rules for merging give the same result in whatever order events arrive. Two devices that were both offline end up with the same chats, and no server decides which one is right.

### Calls that adapt

Voice is Opus. Video uses AV1, HEVC or H.264, whichever both devices can handle. Voice goes first: when the line gets worse, the picture shrinks or pauses and comes back by itself. [How video works](stack/apps/pdf/portable/friends/docs/direct-video.md)

### Updates you can check

Every update is signed, and the apps check the signature, the file and its version before they install it, wherever it was downloaded from. If GitHub can’t be reached, they use a mirror. Where possible, only the difference to your version is downloaded. The [public key](updates/release-public.pem) is in this repository.

## Connect another app

A **connector** is a small program on your computer that links another chat app to SZ Chat. You then read and answer its chats on all your devices, encrypted all the way from your computer.

```mermaid
flowchart LR
    X["Other chat app"] <-->|"its own API"| C["Connector<br/>(your program)"]
    C <-->|"this computer only"| B["Bridge<br/>(run.py)"]
    B <-->|"end-to-end encrypted"| P["SZ Chat on<br/>your devices"]
```

SZ Chat knows nothing about the app behind a connector. It only sees chats, groups and what can be done in them, so a new app needs no change in SZ Chat.

### Connect one that exists

1. Start the connector on your computer and let it show its code.
2. In SZ Chat, tap **Scan QR code** at the top. You can also choose or paste a picture of the code, or open its link.
3. Check the name and choose **Connect**. The app’s chats appear in their own tab.

A code works once, for 10 minutes. It covers all devices of your profile, including those you add later. **Unlink** closes the tab and keeps the messages.

### Write your own in five minutes

You need a Mac with SZ Chat in Applications, and Python 3.9 or newer.

**1. Get the tools and start the bridge.** The app’s own helper only talks to programs we signed, so the connector gets a copy signed on your Mac:

```sh
git clone --depth 1 https://github.com/casimir-engineering/sz-chat
cd sz-chat/plugins
python3 -m pip install -r requirements.txt

mkdir -m 700 ~/.sz-demo
cp "/Applications/SZ Chat.app/Contents/MacOS/szchat-helper" ~/.sz-demo/
codesign --force --sign - ~/.sz-demo/szchat-helper

python3 -B run.py --base ~/.sz-demo --source hello --name "Hello" --helper ~/.sz-demo/szchat-helper
```

**2. Show the code** in a second window, also in `sz-chat/plugins`, and scan it with SZ Chat:

```sh
python3 -B connect.py --base ~/.sz-demo --helper ~/.sz-demo/szchat-helper
```

<img src="docs/images/phone-first-connector.jpg" alt="The example answering on a phone" width="230" align="right">

**3. Save this as `hello.py`** in the same folder and run it in a third window with `python3 -B hello.py`:

```python
from connector import Connector

c = Connector.open('~/.sz-demo')
chat = dict(thread='Mina', sender='Mina', can_reply=True)

c.thread('mina', title='Mina', can_reply=True)
c.publish('mina', 'hello', text='Hi! Write me something.', **chat)

def handle(a):
    if a.kind == 'message':
        c.finish(a, 'sent', message_id='you-' + a.reply_id)
        c.publish('mina', 'echo-' + a.reply_id, text='You said: ' + a.text, **chat)

c.serve(handle)
```

Mina now answers whatever you write. For a real app, call its API where the example echoes.

<br clear="right">

Connectors can also pass on groups and members, photos, files, voice messages, stickers, quotes, reactions, edits, older messages, contacts and friend requests. A chat only offers what its connector says it can do. The [connector guide](plugins/README.md) explains every call, and [PROTOCOL.md](plugins/PROTOCOL.md) has the exact format.

**Keep in mind:** a connector can read the chats it passes on, and so can anyone who scans its code. Only run ones you trust, and check whether the other app’s terms allow it.

## Build from source

| Folder | What’s in it |
|---|---|
| [`stack`](stack/apps/pdf/portable/friends) | Friends, the shared core: encryption, connections, storage, sync and calls |
| [`android`](android/TMessagesProj_AppFriends/README.md) | The Android app, in Kotlin |
| [`ios`](ios/Friends/README.md) | The iPhone app, in Swift. The Mac app shares some of its code |
| [`desktop`](desktop/SZChat/README.md) | The Mac and Windows app, in C++ with Qt |
| [`plugins`](plugins/README.md) | The bridge and the Python library for connectors |
| [`updates`](updates/README.md) | Signing, checking and publishing releases |

Keep the folders together, because they use each other.

```sh
./android/TMessagesProj_AppFriends/build.sh :assemblePreview   # Android
cd ios/Friends && ./build.sh                                   # iPhone simulator
SZCHAT_LOCAL_ONLY=1 ./desktop/SZChat/build.sh                  # Mac, for this computer only
```

Run each from the top folder. What to install first is in each folder’s README. Windows is built on GitHub, and its [workflow](.github/workflows/windows.yml) shows every step. Signing keys are not in the repository.

## Credits and licenses

The interface builds on the open-source apps of Telegram: [Android](https://github.com/DrKLO/Telegram), [Desktop](https://github.com/telegramdesktop/tdesktop) and [iOS](https://github.com/TelegramMessenger/Telegram-iOS). SZ Chat isn’t made by Telegram, and doesn’t use its accounts, servers or chats.

Licenses: [Android app](android/LICENSE) (GPL 2), [desktop app](desktop/LICENSE) (GPL 3, see also its [notices](desktop/LEGAL)) and [Friends](stack/apps/pdf/portable/friends/LICENSE) (Apache 2.0, see also its [notices](stack/apps/pdf/portable/friends/NOTICE)). Parts by others keep their own licenses.
