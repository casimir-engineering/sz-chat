# SZ Chat source for a dedicated Android emulator

This optional companion forwards visible message previews from one selected
Android app to [the paired local bridge](../bridge.py). It starts off with
no app selected. Recent messages and replies have separate switches, both
off by default.

Android notification access is broad. Use a dedicated emulator with only the
accounts you intend to bridge. The paired computer can read accepted previews
and, when enabled, send replies through the selected app. Sensitive text
filters can miss secrets or reject ordinary messages.

## Setup

1. Build with JDK 17, Android platform 36 and build tools 36.0.0. Set
   `ANDROID_HOME` to the Android SDK, then run `./build.sh` from this folder.
   Install `out/source.apk` on the dedicated emulator. The local test signing
   key in `out/` is for emulator use only.
2. Start the bridge receiver with the exact source package and a fresh
   private key. On the selected emulator, use
   `adb -s "$ANDROID_SERIAL" reverse tcp:38473 tcp:38473`.
3. Open **SZ Chat source**, allow Android notification access and allow the
   running status notification. Select the same package in **Choose app**.
   Choose which optional features to allow. Enter the 43-character bridge
   key in the masked field. Tap **Start forwarding**.
4. Use **Stop forwarding** or **Stop** on the status notification to clear
   the in-memory key, reply targets and queued work. Revoke access in Android
   Settings to disconnect the listener. Remove the port mapping with
   `adb -s "$ANDROID_SERIAL" reverse --remove tcp:38473`. Stopping cannot
   recall a submitted message. Restarting the process turns forwarding off.

## Optional features

**Include recent messages in active notifications** reads current
`MessagingStyle` entries from the past 24 hours, up to 25 per notification
and 96 total at startup. Only notifications with a matching visible latest
message qualify. Earlier entries require a stable conversation shortcut.
Android can hide the entire notification when any entry is sensitive.
The source never opens a chat, reads historic extras, follows attachment
URIs or retrieves dismissed notifications.

**Allow the bridge to send replies** enables authenticated polling. Only the
latest incoming entry can be a target, including on a current notification
imported at startup. A reply must match the original source, keyed conversation
shortcut and exact event. Immediately before submitting, the source checks
that the same notification and unique free-form Android Reply action remain
active, belong to the selected app and have no conflicting conversation
shortcut or shared action. It sends through Android RemoteInput only.
Missing shortcuts, duplicate actions, changed notifications, dismissals,
locked screens and loss of access prevent dispatch. The source never uses
display names to address replies.

Each target is single-use for that session. Requests expire after five
minutes. A submitted reply means Android accepted the action. Only the
source app can confirm delivery. Uncertain sends are never retried. To
prevent replay across restarts, the app commits keyed reply ID hashes
and timestamps before dispatch. It prunes entries older than seven days
on the next reservation and refuses additional sends at 4,096 entries.

## Delivery and limits

Only `CATEGORY_MESSAGE` plus `MessagingStyle` posts with a visible matching
latest message qualify. The sender package, UID and signer must match. The
listener skips system apps, other profiles, locked or sleeping devices,
ongoing events, summaries, hidden or secret content, local-only posts,
attachments, outgoing replies and common credential or verification-code
patterns. The default mode forwards only the newest preview from new posts.
Without a conversation shortcut, changing a notification tag or ID can split
a read-only thread.

The app stores no messages or bridge keys on disk. Each JSON payload is
compressed with gzip and authenticated and encrypted with AES-256-GCM
before transmission. Traffic goes only to loopback port 38473 at
`/v1/events`, `/v1/replies` and `/v1/results`. Redirects and proxies are
disabled. Delivery is best effort. Connectivity failures, dropped updates
and process restarts can cause gaps. On connection errors or HTTP 503 the
source retries sealed previews and results after 300 ms and 1,200 ms.
Retries stop when access, the selected app or the unlocked session changes.

## Synthetic verification

Run these local checks with JDK 17.

```sh
mkdir -p out/unit
javac -d out/unit src/Envelope.java src/Policy.java src/Delivery.java tests/Rules.java
java -cp out/unit app.shenzhen.source.Rules
```

For integration, use only a fresh, unlocked, English AVD named `szPlugins34`
on port 5648 with no accounts, API 35 and the bridge's Python dependencies.
The guarded test grants notification access through Android Settings and
uses two synthetic packages. It checks the receiver queue, active imports,
real RemoteInput dispatch to two identically named rooms, rejected unsafe
actions, stop, restart and permission revocation. It removes the packages
and port mapping. It does not use an external delivery sink.

```sh
./build.sh --fixtures
python3 -B tests/emulator.py
```
