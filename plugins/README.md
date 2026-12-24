# Linked apps in SZ Chat

See your conversations from another app in SZ Chat, and answer them there.

## Connect an app

You need the SZ Chat app on this Mac, SZ Chat on your phone and Python 3.9 or later with `cryptography` (`python3 -m pip install -r requirements.txt`). This example connects an app called Example Chat. Give each app its own `--base` folder.

1. Start the bridge and keep it running. It restarts by itself when something stops. Later, `--base` is enough.

   ~~~sh
   python3 -B run.py --base ~/.sz-example --source example --name "Example Chat"
   ~~~

2. In a second window, show the code, then scan it in SZ Chat with **Scan QR code**. It works once, for 10 minutes. Run the command again for a new one.

   ~~~sh
   python3 -B connect.py --base ~/.sz-example
   ~~~

3. Start the app's source. Its conversations appear in SZ Chat with the first message or conversation it publishes.

To start the bridge at every login of this Mac, run `python3 -B install_agent.py --base ~/.sz-example`. Add `--print` to only see what it installs, or `--remove` to stop it. Its log is `run.log` in the base folder.

- **Another device:** run `connect.py` again and scan with it. Up to 5 devices get every message, and a new one gets the earlier ones too. A reply from one shows on the others. Your devices that share one SZ Chat account count as one: scan with any of them, and the app shows on all.
- **Remove a device:** `connect.py --base ~/.sz-example --devices` lists them, `--remove ID` stops messages to one.
- **Codes from your own program:** `run.py` also makes codes and lists devices over HTTP, see [PROTOCOL.md](PROTOCOL.md#codes-from-the-running-source). Anyone with a code can read all conversations, so put your own sign-in in front.
- **From a container or virtual machine:** start `run.py` with `--host` and an address it can reach. The traffic to that address is not encrypted by itself: messages are sealed, but codes and `codes.key` are readable on the way. Never use it on a network you share.
- **Upgraded from a version for one phone:** it stays connected. Publish the conversations once more, so that a second device gets them too.
- **Two apps at once:** give the second one another port, with `--port` on `run.py` and in its source.
- **Another place for SZ Chat:** pass `--helper` with the path of `szchat-helper` to every command.

The base folder holds the source's key (`key`), the key for codes (`codes.key`), the last 200,000 messages with small pictures (`queue`, encrypted, up to about 400 MB of pictures) and the profile that sends to you (`sender`). Photos and files pass through it only while they are sent, up to 2 GB at a time. Keep it private and outside this checkout.

To set up each part by hand, for example for a read-only feed, see [friends-sink](friends-sink/README.md).

## Use the folder

Each app has its own folder. Search it by sender, conversation title or text, and open a conversation to reply. Linked conversations can also be added to your own folders. Assistant cannot see them.

**Unlink** closes the folder and keeps its messages. Linking again brings everything back, also in your own folders. Stop `run.py` to stop forwarding.

An app connected without a code must be linked once: open chat folders and choose **App folders** on Android, **Linked apps** on iOS or **Manage linked apps…** on Mac. Check the source ID and the sending contact, then confirm **Link**.

## Write a connector

A connector is your program between the other app and `run.py`. Use the app’s authorized API or webhook. This one connects a made-up app whose folder is `~/.sz-demo`:

~~~python
from connector import Connector, Media, Member

c = Connector.open('~/.sz-demo')

c.thread('room-7', title='Support', group=True, can_reply=True, features=('photo', 'quote', 'react'))
c.members('room-7', [Member('ada', 'Ada', picture='/pictures/ada.jpg'), Member('sam', 'Sam', me=True)])
c.publish('room-7', 'msg-1', thread='Support', sender='Ada', sender_id='ada', group=True, can_reply=True,
          text='Hello', message_timestamp_ms=1798100000000)
c.publish('room-7', 'msg-2', thread='Support', sender='Ada', sender_id='ada', group=True, can_reply=True,
          media=Media.of('/pictures/desk.jpg'))

def handle(a):
    if a.kind == 'message':
        path = c.save(a, '/tmp/outbox') if a.media else None
        sent = app.send(a.thread_id, a.text, path, quote=a.message_id, key=a.reply_id)   # your code
        c.finish(a, 'sent', message_id=sent)
    elif a.kind == 'react':
        app.react(a.message_id, a.emoji, a.on)
    elif a.kind == 'fetch':
        c.give(a, a.media.ref, root='/pictures')

c.serve(handle)
~~~

**IDs are the app’s own.** They come back with every action, so there is nothing to map. The same IDs again never make a second message. Any call can raise `OSError`: the bridge is busy or not running, make the same call again. `ValueError` means it will never be accepted like this.

**What you publish**

| Call | Use it for |
|---|---|
| `thread` | a chat, with or without messages, and every change of its title, `picture`, `can_reply` or `features` |
| `members` | the complete list; whoever is missing has left. Or only changes: `complete=False, left=['ada']` |
| `publish` | a message. `media=`, `quote='msg-1'`, `mentions=['sam']`, `mentions_me=True` for @all, `notice=True` for a line such as “Ada joined” |
| `publish(..., from_me=True)` | what the person wrote in the other app |
| `publish(..., history=True)` | older messages you import: not unread, no notification |
| `publish(..., update=True)` | new text, or a photo that arrived later. What you leave out stays. `edited=True` when a person changed it |
| `recall`, `reactions` | a message taken back, with `history=True` if that was before the import; all reactions to a message, as `{'👍': ['ada']}` |
| `request` | someone who asks to become a contact, and later what became of it |
| `icon` | the app’s icon |

`features` is what the person can do in that chat besides text: `photo`, `file`, `voice`, `quote`, `mention`, `react`, `recall`, `edit`, `read`. List only what `handle` does.

**Photos and files.** Publish a small preview and `ref`, your own note of where the original is. The original stays where it is until someone opens it: then you get `fetch` with your `ref`, and `give` a path, bytes or an open file. A path that leads through a link, or out of `root`, is refused. `Media.of(path)` makes the preview with Pillow if it is installed, or on a Mac. A picture that cannot be made small is left out. A preview has up to 12 KB, a chat or member picture 64 KB, the icon 16 KB, a file 2 GB.

**What you get back.** `a.kind` is `message`, `react`, `recall`, `edit`, `read`, `fetch`, `accept` or `decline`. `a.message_id` is the message it is about, for a `message` the one it quotes.

- Actions of one chat come in order, one at a time. Other chats go on meanwhile.
- Returning without `finish` means sent. An exception means failed. Use `'submitted'` if the app took the message without confirming it, `'expired'` if the chat is gone, and `c.later(a)` to get the action again within 90 seconds.
- Pass the app’s ID of what you sent as `message_id`. When you publish that message later, it does not show twice.
- Actions wait up to 24 hours for a connector that is not running. If it stopped before `finish`, the action comes again as soon as it is back, with `a.again`: check whether it went out before you send it.
- Check that you may write to the chat, and never pick a chat by its title.

**Text only.** `AppSource` in `source_api.py` is the earlier, smaller API: `thread`, `publish`, `next_reply` and `finish`, one reply at a time. It keeps working. Its `publish` returns an ID that `reply.event_id` refers to, so save it with your own.

## Other sources

**Android notifications** use the separate [emulator listener](android-source/README.md). Run the bridge on the emulator host, set up by hand as in [friends-sink](friends-sink/README.md), reverse TCP port 38473 over ADB and enter the matching key. Select one app and grant notification access. Recent messages and replies are separate opt-ins. The emulator must be awake and unlocked. Recent import covers up to 24 hours of current messaging notifications, with up to 25 entries each and 96 at startup. Missing, shortened and redacted messages can leave gaps. A reply requires an active, unambiguous Android Reply action and stable conversation shortcut. Changed or dismissed targets expire. Android submission cannot confirm external delivery.

**UX review** sends one explicitly chosen synthetic PNG to OpenRouter and writes suggestions as JSON lines. The model provider receives the image and can charge for usage. Use test identities and no private content. Set `OPENROUTER_API_KEY` only for the review. Review the output before posting it to a separate bridge with the source `ux-review` and its folder in `BASE`.

~~~sh
python3 -B ux_review.py --platform Mac --share-test-png "$TEST_PNG" > "$BASE/review.jsonl"
python3 -B bridge.py post --source ux-review --key "$BASE/key" < "$BASE/review.jsonl"
~~~

## Transport and limits

The source and bridge host can read the content. The sender’s local profile also holds Friends history. Use devices and accounts you control. Friends encrypts messages, replies and results between the paired profiles. The source and receiver exchange sealed frames over IPv4 loopback at port 38473 by default. Each POST of these uses `application/octet-stream`, the ASCII header `SZP1`, a fresh 12-byte nonce and AES-256-GCM ciphertext with its 16-byte tag. The header is authenticated as additional data. The payload is gzip-compressed UTF-8 JSON. Frames and decoded bodies are each limited to 32 KiB. `/v1/events` queues events, `/v1/replies` polls for requests and `/v1/results` reports outcomes. Pieces of files (`/v1/files`, `/v1/attachments`), pictures (`/v1/pictures`) and member lists (`/v1/members`) travel in frames that start with `SZB1`: nonce, then AES-256-GCM over a length, JSON fields and up to 1 MiB of bytes. Reply requests expire after 24 hours.

For JSON lines via `bridge.py post`, supply `source`, `event_id`, `thread_id`, `thread`, `sender`, `text` and `timestamp_ms`. The first three are ASCII identifiers up to 128 characters starting with a letter or digit, followed by letters, digits, underscores, dots or hyphens. Raw event IDs must be unique within each conversation. Thread titles and senders allow 120 characters each, text 3,000. Optional fields are `app_name` (80 characters), `can_reply` (boolean), `message_timestamp_ms` (positive UTC epoch milliseconds) and those in [PROTOCOL.md](PROTOCOL.md). The transport timestamp must be within the past seven days or at most five minutes ahead. Original message times can be older. Future times are limited to five minutes ahead of the receiver clock.

HTTP 204 on an event means durable queue admission or a duplicate. `run.py` keeps sealed events for devices that connect later. `bridge.py serve` passes on text and conversations only; photos show as `[Photo]`. The receiver clears the sealed payload after local Friends outbox acceptance and keeps a keyed receipt for eight days. Unsent events stay queued. Limits of `bridge.py serve` are 4,096 pending events and 100,000 total pending events plus receipts. HTTP 503 signals temporary backpressure. Use `bridge.py pending` with the same source, state and key to count pending events.

## Offline verification

Run `python3 -B -m unittest test_bridge test_source_api` from `plugins`. With isolated desktop QA binaries, run `python3 -B test_pipeline.py --bin "$QA_BIN"` for a local Friends round trip. Run `python3 -B test_archive.py --bin "$QA_BIN"` for an API import across multiple pages, including search and a simulated upstream receipt. The optional `--android` test requires the [dedicated synthetic AVD and fixture APKs](android-source/README.md#synthetic-verification). No personal account or live OpenRouter request is needed.
