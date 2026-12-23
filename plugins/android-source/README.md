# SZ Chat source for a dedicated Android emulator

This optional companion forwards the newest visible text from an Android
messaging notification to [the local bridge](../bridge.py). One package and
one key are active at a time. It starts off with no app selected. It never
opens a source chat, imports history, follows an attachment URI or replies.

Android notification access is broad. Use a dedicated emulator with only the
accounts you intend to bridge. The bridge on your computer can read accepted
previews. The filters can miss sensitive text or reject ordinary messages.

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
   Enter the 43-character bridge key in the masked field. Tap **Start forwarding**.
4. Use **Stop forwarding** or **Stop** on the status notification to clear the
   in-memory key and discard queued work. Revoke access in Android Settings to
   disconnect the listener. Remove the port mapping with
   `adb -s "$ANDROID_SERIAL" reverse --remove tcp:38473`. Stopping cannot
   recall a preview already sent.

## Delivery and limits

Only new `CATEGORY_MESSAGE` plus `MessagingStyle` posts with a visible matching
latest message qualify. The sender package, UID and signer must match. The
listener skips system apps, other profiles, locked or sleeping devices, ongoing
events, summaries, hidden or secret content, local-only posts, attachments,
outgoing replies and common credential or verification-code patterns.

The source compresses the JSON with gzip and authenticates and encrypts it
with AES-256-GCM before queuing it. The only destination is the loopback
`/v1/events` endpoint. Redirects and proxies are disabled. Opaque keyed IDs
let the receiver reject repeated events. Without a conversation shortcut,
a source app changing its notification tag or ID can split a thread.

The app stores no messages or keys on disk. Delivery is best effort. Dropped
notifications, batches containing several messages, connectivity failures and
process restarts can cause gaps. Restarting the process turns forwarding off.
Connection errors and HTTP 503 get two short retries after 300 ms and
1,200 ms. Retries reuse only the sealed frame and stop when access, the selected
app or the unlocked session changes. Other HTTP responses are final.

## Synthetic verification

Run these local checks with JDK 17.

```sh
mkdir -p out/unit
javac -d out/unit src/Envelope.java src/Policy.java src/Delivery.java tests/Rules.java
java -cp out/unit app.shenzhen.source.Rules
```

For integration, use only a fresh, unlocked, English AVD named `szPlugins34`
on port 5648 with no accounts, API 35 and the bridge's Python dependencies.
The guarded test grants notification access through Android Settings, posts
synthetic messages from two fixtures, checks the receiver queue, exercises
stop, restart and permission revocation, and removes its packages and port
mapping. It does not use an external delivery sink.

```sh
./build.sh --fixtures
python3 -B tests/emulator.py
```
