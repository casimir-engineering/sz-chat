# Friends Sink

`friends_sink.py` is a local bridge from one structured event stream to one direct Friends conversation. It runs the SZ Chat helper with a dedicated profile, verifies one configured accepted direct friend, then sends an ordinary Friends `send_message`. The helper encrypts and routes that message using the existing Friends service.

The process never reads the normal SZ Chat profile. It requires a private profile directory created by `init-profile`, an explicit helper path, and an explicit recipient conversation ID. It does not select a recipient by name or send to groups.

## Set up the dedicated profile

From the plugins/friends-sink directory, use the account that will run the bridge. Set HELPER to the path of the online szchat-helper executable. On Mac the installed app contains it at `/Applications/SZ Chat.app/Contents/MacOS/szchat-helper`. Keep the profile path short enough for the Unix socket.

~~~sh
export PROFILE="$HOME/.sz-ux/sender"
python3 -B friends_sink.py --init-profile --profile "$PROFILE"
python3 -B friends_sink.py --helper "$HELPER" --profile "$PROFILE" --set-name 'UX review'
python3 -B friends_sink.py --helper "$HELPER" --profile "$PROFILE" --show-id
~~~

Check your receiving Friends ID, then set FRIENDS_ID to that value. Send one request from the dedicated profile and accept it in SZ Chat.

~~~sh
python3 -B friends_sink.py --helper "$HELPER" --profile "$PROFILE" --pair-to "$FRIENDS_ID"
python3 -B friends_sink.py --helper "$HELPER" --profile "$PROFILE" --contacts
~~~

If pairing in the other direction, check incoming requests with `--requests` and use `--accept-request` with the exact conversation ID. Confirm that the expected contact appears in `--contacts` and set RECIPIENT to this contact's conversation ID. The [receiver setup](../README.md) shows how to keep the sender running.

## Delivery

The `--pipe` mode accepts one event per line and flushes a JSON acknowledgment with `accepted` and `event_id` for each successful send. Use `--once` for a single event. The sender uses the first 128 bits of a SHA-256 digest over the source and event identifiers as a stable Friends client token. A failed request stops the sender without acknowledging that event. The bridge can retry it. Acceptance means the local Friends outbox owns the message. Receipt by the remote device depends on connectivity.

## Local integration test

From the repository root with the isolated desktop QA binaries already built, run `python3 -B plugins/test_pipeline.py --bin "$QA_BIN"`. This creates disposable profiles and tests loopback delivery, duplicate handling, folder membership and search. No personal account or physical device is used.
