# Linked apps in SZ Chat

A local bridge connects one source to one accepted SZ Friends contact. On the receiving device, a linked app gets its own folder with separate conversations, unread counts and search. A source can be read-only or accept text replies. Use one dedicated Friends profile, key and queue per source.

## Set up the bridge

Run from `plugins` with Python 3.10 or later under a private OS account. This example uses a synthetic source named `demo.chat`. For Android, use the chosen app’s exact package ID from the start. Keep state outside the checkout and use a separate loopback port for each simultaneous receiver.

~~~sh
umask 077
python3 -m venv "$HOME/.sz-plugin-env"
. "$HOME/.sz-plugin-env/bin/activate"
python3 -m pip install -r requirements.txt
export SOURCE=demo.chat
export BASE="$HOME/.sz-$SOURCE"
mkdir -p "$BASE"
python3 -B bridge.py init --key "$BASE/key"
~~~

Follow the [dedicated profile setup](friends-sink/README.md#set-up-the-dedicated-profile) through pairing. Return to `plugins` with `HELPER`, `PROFILE` and `RECIPIENT` set in the same shell. Start one foreground bridge process. The sender guide shows the same command.

~~~sh
python3 -B bridge.py serve --source "$SOURCE" --state "$BASE/queue" --key "$BASE/key" \
  --sink python3 -B friends-sink/friends_sink.py --pipe --replies \
  --helper "$HELPER" --profile "$PROFILE" --recipient "$RECIPIENT"
~~~

Omit `--replies` for a read-only feed. Even with `--pipe --replies`, the adapter must explicitly enable replies on each eligible event. Omit the entire `--sink` command to queue events locally without forwarding them. Run only one receiver per state directory. Keep the 32-byte key private and preserve it with its queue.

## Link the folder

1. Publish the first event and wait for the dedicated sender’s message to arrive in SZ Chat.
2. Open chat folders. Choose **App folders** on Android, **Linked apps** on iOS or **Manage linked apps…** on Mac. Verify the source ID and sending contact, then confirm **Link**. The source supplies its display name.
3. Select the app folder. Search by sender, conversation title or text. Two rooms with identical names remain separate when their IDs differ. Open a room to reply to its latest eligible incoming event.

Messages imported by older single-feed versions have no conversation IDs. Reimport them from the source to populate individual chats.

Linking hides the original sender chat in the main list. App conversations stay outside Assistant. **Unlink** closes the folder and keeps the original Friends history. Stop the source separately to stop forwarding. Writing directly to the sender’s ordinary chat does not send an app reply.

## Build an API adapter

Use the upstream service’s authorized API or webhook. From `plugins`, this synthetic example assumes a running `demo.chat` bridge and the same `BASE` as above.

~~~python
from pathlib import Path
import os
import bridge
from source_api import AppSource

path = Path(os.environ['BASE']) / 'key'
s = AppSource(bridge.read_key(path), 'demo.chat', 'Demo', port=38473)
ts = bridge.now() - 60_000
eid = s.publish('room-7', 'msg-1', thread='Support', sender='Ada',
                text='Hello', can_reply=True, message_timestamp_ms=ts)
~~~

`can_reply` defaults to `False`. Reuse the same upstream room and message IDs across retries. Persist the returned `eid` with its source, upstream room and message IDs before polling. The optional `message_timestamp_ms` preserves the original UTC epoch time in milliseconds for an authorized historical import. The adapter sets a fresh transport timestamp independently. Import older entries first and mark historical entries read-only unless the upstream service still supports that exact target.

~~~python
r = s.next_reply()
~~~

One authenticated long poll returns `None` when idle or an immutable reply with `r.source`, `r.thread_id`, `r.event_id`, `r.text`, `r.reply_id` and `r.timestamp_ms`. Use one poller per source and finish the current reply before polling again.

- Look up `r.event_id` in the saved mapping. Verify the source and thread and check current write permission. Never infer a destination from names. If the target is no longer valid, call `s.finish(r, 'expired')`.
- Send `r.text` to the exact upstream target with `r.reply_id` as the idempotency key. Persist the outcome across restarts. A lease can expire after 30 seconds and return the same request. Resolve uncertain outcomes before attempting another send.
- Call `s.finish(r, 'sent')` only after the upstream service confirms the send. Use `'submitted'` for an accepted handoff without confirmation or `'failed'` for a definite failure. If reporting the result fails, retry `finish` with the same object and status. Never repeat the upstream action just to report its result.

## Other sources

**Android notifications** use the separate [emulator listener](android-source/README.md). Run the bridge on the emulator host, reverse TCP port 38473 over ADB and enter the matching key. Select one app and grant notification access. Recent messages and replies are separate opt-ins. The emulator must be awake and unlocked. Recent import covers up to 24 hours of current messaging notifications, with up to 25 entries each and 96 at startup. Missing, shortened and redacted messages can leave gaps. A reply requires an active, unambiguous Android Reply action and stable conversation shortcut. Changed or dismissed targets expire. Android submission cannot confirm external delivery.

**UX review** sends one explicitly chosen synthetic PNG to OpenRouter and writes suggestions as JSON lines. The model provider receives the image and can charge for usage. Use test identities and no private content. Set `OPENROUTER_API_KEY` only for the review. Review the output before posting it to a separate read-only bridge configured with `SOURCE=ux-review`.

~~~sh
python3 -B ux_review.py --platform Mac --share-test-png "$TEST_PNG" > "$BASE/review.jsonl"
python3 -B bridge.py post --source ux-review --key "$BASE/key" < "$BASE/review.jsonl"
~~~

## Transport and limits

The source and bridge host can read the content. The sender’s local profile also holds Friends history. Use devices and accounts you control. Friends encrypts messages, replies and results between the paired profiles. The source and receiver exchange sealed frames over IPv4 loopback at port 38473 by default. Each POST uses `application/octet-stream`, the ASCII header `SZP1`, a fresh 12-byte nonce and AES-256-GCM ciphertext with its 16-byte tag. The header is authenticated as additional data. The payload is gzip-compressed UTF-8 JSON. Frames and decoded bodies are each limited to 32 KiB. `/v1/events` queues events, `/v1/replies` polls for requests and `/v1/results` reports outcomes. Reply requests expire after five minutes.

For JSON lines via `bridge.py post`, supply `source`, `event_id`, `thread_id`, `thread`, `sender`, `text` and `timestamp_ms`. The first three are ASCII identifiers up to 128 characters starting with a letter or digit, followed by letters, digits, underscores, dots or hyphens. Raw event IDs must be unique within each conversation. Thread titles and senders allow 120 characters each, text 3,000. Optional fields are `app_name` (80 characters), `can_reply` (boolean) and `message_timestamp_ms` (positive UTC epoch milliseconds). The transport timestamp must be within the past seven days or at most five minutes ahead. Original message times can be older. Future times are limited to five minutes ahead of the receiver clock.

HTTP 204 on an event means durable queue admission or a duplicate. After local Friends outbox acceptance, the receiver clears its sealed event payload and keeps a keyed receipt for eight days. Unsent events stay queued. Limits are 4,096 pending events and 100,000 total pending events plus receipts. HTTP 503 signals temporary backpressure. Use `bridge.py pending` with the same source, state and key to count pending events.

## Offline verification

Run `python3 -B -m unittest test_bridge test_source_api` from `plugins`. With isolated desktop QA binaries, run `python3 -B test_pipeline.py --bin "$QA_BIN"` for a local Friends round trip. Run `python3 -B test_archive.py --bin "$QA_BIN"` for an API import across multiple pages, including search and a simulated upstream receipt. The optional `--android` test requires the [dedicated synthetic AVD and fixture APKs](android-source/README.md#synthetic-verification). No personal account or live OpenRouter request is needed.
