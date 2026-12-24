# Friends Sink

`friends_sink.py` is a local bridge between one source and one accepted direct Friends contact. The dedicated sender uses the SZ Chat helper to exchange encrypted events, optional text replies and results. SZ Chat groups each source’s conversations into a separate linked app folder.

The process never reads the normal SZ Chat profile. It requires a private profile directory created by `init-profile`, an explicit helper path, and an explicit recipient conversation ID. It does not select a recipient by name or send to groups.

## Set up the dedicated profile

[`run.py` and `connect.py`](../README.md#connect-an-app) do all of this with one code to scan, for up to 5 devices. By hand, for one contact, start in `plugins` and choose the source's ID and a private folder:

~~~sh
umask 077
export SOURCE=demo.chat BASE="$HOME/.sz-demo"
mkdir -p "$BASE"
python3 -B bridge.py init --key "$BASE/key"
~~~

Keep using this shell. The commands below use the installed Mac helper. On other systems set `HELPER` to the online `szchat-helper` executable. Keep the profile path short enough for the Unix socket.

~~~sh
cd friends-sink
export HELPER="/Applications/SZ Chat.app/Contents/MacOS/szchat-helper"
export PROFILE="$BASE/sender"
python3 -B friends_sink.py --init-profile --profile "$PROFILE"
python3 -B friends_sink.py --helper "$HELPER" --profile "$PROFILE" --set-name "$SOURCE"
python3 -B friends_sink.py --helper "$HELPER" --profile "$PROFILE" --show-id
~~~

Check your receiving Friends ID, then set `FRIENDS_ID` to that value. Send one request from the dedicated profile and accept it in SZ Chat.

~~~sh
python3 -B friends_sink.py --helper "$HELPER" --profile "$PROFILE" --pair-to "$FRIENDS_ID"
python3 -B friends_sink.py --helper "$HELPER" --profile "$PROFILE" --contacts
~~~

If pairing in the other direction, check incoming requests with `--requests` and use `--accept-request` with the exact conversation ID. Confirm that the expected contact appears in `--contacts`. Set `RECIPIENT` to its exact conversation ID. A display name or group cannot be used as the recipient. Keep this profile dedicated to the source. Linking hides its ordinary chat in the main list.

## Enable the return channel

Run the receiver with the sender as a persistent child. Keep `--sink` and its arguments last.

~~~sh
cd ..
python3 -B bridge.py serve --source "$SOURCE" --state "$BASE/queue" --key "$BASE/key" \
  --sink python3 -B friends-sink/friends_sink.py --pipe --replies \
  --helper "$HELPER" --profile "$PROFILE" --recipient "$RECIPIENT"
~~~

After the first event arrives, open chat folders in SZ Chat. Verify the source ID and sending contact before linking the app. Select its folder to search individual conversations. Unlinking preserves the original messages. Stop the bridge separately to stop forwarding.

- `--pipe` alone forwards read-only events. `--once` processes a single read-only event.
- `--pipe --replies` also exchanges requests and results through the configured Friends contact. Only an event marked `can_reply=true` can accept replies. An ordinary Friends text sent to the sender is never an app command.
- The helper verifies the configured peer, source, thread and original event. The [connector](../README.md#write-a-connector) must verify its own upstream destination and permissions before acting. The Android listener requires a separate reply grant and an exact, active notification action.

## Delivery and history

The local pipe reads UTF-8 JSON lines. A successful event acknowledgment includes `accepted` and `event_id`. It means the local Friends outbox owns the message. A failed event remains queued for retry. Stable client tokens derive from the recipient, source, conversation and event IDs. Upstream adapters must also deduplicate `reply_id` across restarts.

The optional `message_timestamp_ms` is the original UTC epoch time in milliseconds for a historical message. Keep `timestamp_ms` fresh for queue admission. The sink preserves the original time when present. The newest message, or the conversation record if there is one, controls reply availability.

A reply starts as `queued`. The receiver delivers it to the source through an authenticated encrypted loopback poll. A request waits up to 24 hours for its source. The source reports `submitted` for a handoff, `sent` for upstream confirmation, `failed` for failure or `expired` for a stale target. Friends carries the result back to the original conversation. Neither the adapter nor the bridge can infer recipient delivery from Android accepting a Reply action.

## Local integration test

From the repository root with isolated desktop QA binaries, run `python3 -B plugins/test_pipeline.py --bin "$QA_BIN"`. This uses disposable Friends profiles to test linked conversations, search, duplicate handling and the return channel. Add `--android` only with the [dedicated emulator fixtures](../android-source/README.md#synthetic-verification) prepared.
