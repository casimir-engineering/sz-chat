# SZ Chat plugin feeds

A source emits events. The receiver on the same server checks and queues them, then a dedicated SZ Friends account forwards each event as a normal encrypted message to one accepted contact. Use a separate account and key for each source. In SZ Chat, create a folder named for that source, select its contact and save. Open the conversation to search message text, sender names and thread titles using normal message search.

This first version is one-way. Threads share a single conversation per source. A message sent back to that account stays in Friends. It cannot post a reply into another app. Only events received after enabling a source are imported. A notification can be shortened, delayed or unavailable. The emulator and bridge host can see the notification contents and the dedicated sender's local Friends history. Only use a device and account you control. Ordinary assistant access rules apply to the resulting chats, including grants for all chats.

## Local receiver

Run from the plugins directory with Python 3.10 or later. Use a private OS account. Keep all state outside the checkout. Use a fresh directory per source, and a separate loopback port for each simultaneous receiver.

~~~sh
umask 077
python3 -m venv "$HOME/.sz-plugin-env"
. "$HOME/.sz-plugin-env/bin/activate"
python3 -m pip install -r requirements.txt
export BASE="$HOME/.sz-ux"
mkdir -p "$BASE"
python3 -B bridge.py init --key "$BASE/key"
python3 -B bridge.py serve --source ux-review --state "$BASE/queue" --key "$BASE/key"
~~~

This queues events without sending anything to Friends. The key file is a private 32-byte random secret encoded as unpadded base64url. The receiver is bound to IPv4 loopback. Keep it private. A queue belongs to a single key and source. Preserve the key while any items remain pending.

To forward the queue, stop the queue-only process. Create a separate sender profile with [friends-sink](friends-sink/README.md) and pair with the receiving account. Confirm the contact. Set HELPER to the online szchat-helper executable, PROFILE to the dedicated profile and RECIPIENT to its accepted direct conversation ID. Then run the receiver with its local sender.

~~~sh
python3 -B bridge.py serve --source ux-review --state "$BASE/queue" --key "$BASE/key" \
  --sink python3 -B friends-sink/friends_sink.py --pipe --helper "$HELPER" \
  --profile "$PROFILE" --recipient "$RECIPIENT"
~~~

Only the local operator supplies the command and recipient. No event can change them. A successful HTTP 204 acknowledges durable queue admission or a duplicate. It does not indicate remote delivery. After Friends accepts an event the receiver deletes the sealed payload and retains a keyed receipt for eight days. Unsent events stay in the encrypted queue for retry. The receiver allows up to 4,096 pending events and 100,000 total receipts plus pending events. HTTP 503 signals backpressure. Run one receiver per state directory. Use the same command with mode **pending** and no sink arguments to count queued events.

## Sources

**UX review** takes one explicitly chosen synthetic PNG, sends it to OpenRouter and writes suggestions as JSON lines. It never captures a screen or edits a project. Set OPENROUTER_API_KEY only for this step. The image is sent to the model provider and usage can incur charges. Use test identities and no private content. Review the suggestions before posting.

~~~sh
python3 -B ux_review.py --platform Mac --share-test-png "$TEST_PNG" > "$BASE/review.jsonl"
python3 -B bridge.py post --source ux-review --key "$BASE/key" < "$BASE/review.jsonl"
~~~

**Android push** uses the separate [emulator notification listener](android-source/README.md). Select one app and use its exact Android package ID as the receiver source instead of ux-review. Run the receiver on the emulator host and reverse TCP port 38473 through ADB. Pair with the matching key. No account passwords, session access or UI automation are required. The source app must issue a supported messaging notification.

**API adapters** can read a documented vendor API or webhook using an authorized integration and pass one object per line to bridge.py post. Each object has exactly seven fields. The source, event_id and thread_id are ASCII identifiers of up to 128 characters. Start with a letter or digit and use letters, numbers, underscore, dot or hyphen. Keep event_id stable and unique within the source across retries. Use up to 120 characters each for thread and sender, up to 3,000 for text, and UTC epoch milliseconds for timestamp_ms. Entries older than seven days or more than five minutes in the future are rejected on arrival.

The HTTP API is POST /v1/events with Content-Type application/octet-stream. Each frame is SZP1, a fresh 12-byte nonce and AES-256-GCM ciphertext with a 16-byte authentication tag. The authenticated additional data is the four ASCII header bytes. Encrypt the gzip-compressed UTF-8 JSON before transmission. Both frame and decoded body are limited to 32 KiB. The command-line client handles this format.

## Offline verification

Run python3 -B -m unittest test_bridge for queue, schema, replay and envelope checks. With the isolated desktop QA binaries built, run python3 -B test_pipeline.py --bin "$QA_BIN" for a real local Friends transfer. It refuses a production helper. No live OpenRouter request or personal account is needed.
