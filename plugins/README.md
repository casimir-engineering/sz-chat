# Linked apps in SZ Chat

See your conversations from another app in SZ Chat, and answer them there.

## Connect an app

You need the SZ Chat app on this Mac, SZ Chat on your phone and Python 3.9 or later with `cryptography` (`python3 -m pip install -r requirements.txt`). This example connects an app called Example Chat. Give each app its own `--base` folder.

1. Give the connector its own copy of the helper, signed on this Mac. The one inside SZ Chat only talks to programs we signed. Do this again after an update of SZ Chat.

   ~~~sh
   mkdir -m 700 ~/.sz-example
   cp "/Applications/SZ Chat.app/Contents/MacOS/szchat-helper" ~/.sz-example/
   codesign --force --sign - ~/.sz-example/szchat-helper
   ~~~

2. Start the bridge and keep it running. It restarts by itself when something stops. Later, `--base` and `--helper` are enough.

   ~~~sh
   python3 -B run.py --base ~/.sz-example --source example --name "Example Chat" --helper ~/.sz-example/szchat-helper
   ~~~

3. In a second window, show the code, then scan it in SZ Chat with **Scan QR code**. It works once, for 10 minutes. Run the command again for a new one.

   ~~~sh
   python3 -B connect.py --base ~/.sz-example --helper ~/.sz-example/szchat-helper
   ~~~

4. Start the app's source. Its conversations appear in SZ Chat with the first message or conversation it publishes.

To start the bridge at every login of this Mac, run `python3 -B install_agent.py --base ~/.sz-example --helper ~/.sz-example/szchat-helper`. Add `--print` to only see what it installs, or `--remove` to stop it. Its log is `run.log` in the base folder.

- **Another device:** run `connect.py` again and scan with it. Up to 5 devices get every message, and a new one gets the earlier ones too. A reply from one shows on the others. Your devices that share one SZ Chat account count as one: scan with any of them, and the app shows on all.
- **Remove a device:** `connect.py --base ~/.sz-example --devices` lists them, `--remove ID` stops messages to one.
- **Codes from your own program:** `run.py` also makes codes and lists devices over HTTP, see [PROTOCOL.md](PROTOCOL.md#codes-from-the-running-source). Anyone with a code can read all conversations, so put your own sign-in in front.
- **From a container or virtual machine:** start `run.py` with `--host` and an address it can reach. The traffic to that address is not encrypted by itself: messages are sealed, but codes and `codes.key` are readable on the way. Never use it on a network you share.
- **Upgraded from a version for one phone:** it stays connected. Publish the conversations once more, so that a second device gets them too.
- **Two apps at once:** give the second one another port, with `--port` on `run.py` and in its source.
- **The helper:** give `--helper` with every command that starts the bridge, shows a code or lists devices.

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
c.members('room-7', [Member('ada', 'Ada', picture='/pictures/ada.jpg', username='ada_l', chat='dm-ada'), Member('sam', 'Sam', me=True)])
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
| `thread` | a chat, with or without messages, and every change of its title, `picture`, `can_reply` or `features`. In a chat of two also the other person’s `username` and `phone`, and `details=[('Region', 'Lisbon')]`: up to 12 more lines your app shows about them, in its order. Give all three every time: what is missing goes. `reaction_choices=['👍', '❤️']` if one may react only with certain emoji, or `'any'` |
| `members` | the complete list; whoever is missing has left. Or only changes: `complete=False, left=['ada']`. A `Member` can have `username` and `phone`, to be copied from their profile, and `chat`, the ID of your chat of two with them |
| `contacts` | the app’s whole contact list, also people without a chat, see below |
| `publish` | a message. `media=`, `quote='msg-1'`, `mentions=['sam']`, `mentions_me=True` for @all, `notice=True` for a line such as “Ada joined” |
| `publish(..., from_me=True)` | what the person wrote in the other app |
| `publish(..., history=True)` | older messages you import: not unread, no notification |
| `publish(..., card=Card('Title', url='https://…'))` | a link, article, mini app, place or contact that someone shared, see below |
| `publish(..., coming=Coming('photo'))` | a picture you don’t have yet, see below |
| `publish(..., translation={'language': 'en', 'text': '…'})` | the translation that your app already has, see below. `text` is always the original |
| `publish(..., update=True)` | new text, or a photo that arrived later. What you leave out stays. `edited=True` when a person changed it |
| `publish(..., partial=True)` | the beginning of a long text, when you don’t have the rest yet, see below |
| `remove` | a message that was your mistake, such as one sent twice: it goes without a trace. Apps from before this show “Message taken back” |
| `recall`, `reactions` | a message taken back, with `history=True` if that was before the import; all reactions to a message, as `{'👍': ['ada']}` |
| `request` | someone who asks to become a contact, and later what became of it |
| `icon` | the app’s icon, and `scheme='…'` if you have links that open the app |

`features` is what the person can do in that chat besides text: `photo`, `file`, `voice`, `quote`, `mention`, `react`, `recall`, `edit`, `read`, `load`, `contact`, `typing`, `format`, `hide`. List only what `handle` does. If the app has hidden words, never name `format` without `hide`: they would be open.

**Photos and files.** Publish a small preview and `ref`, your own note of where the original is. The original stays where it is until someone opens it: then you get `fetch` with your `ref`, and `give` a path, bytes or an open file. A path that leads through a link, or out of `root`, is refused. `Media.of(path)` makes the preview with Pillow if it is installed, or on a Mac. It is a JPEG; of a picture with a clear background a WebP or PNG that keeps it. A picture that cannot be made small is left out. A file you don't have yet is announced the same way, with size 0: `Media('video', 'Video.mp4', 0, ref='…', preview=…, duration_ms=…)`. The person sees it loading until you `give` it, for hours if need be. One you will never have, because it is too long or too big for instance: `too_big=True`; learnt only at the `fetch`: publish the message again with it and finish with `'gone'`. Photos and voice messages up to 10 MB are fetched as soon as the chat is open. `on_tap=True` if that must wait until a person asks for this one. A preview has up to 12 KB, a chat or member picture 64 KB (a larger one is made smaller, up to 640 px wide; give the largest you have, as it also fills the screen), the icon 16 KB, a file 2 GB.

**A picture that is still on its way.** `coming=Coming('photo', width=1080, height=1440)`, or `'video'` or `'sticker'`, in place of `media`. People see an empty picture of that kind. Publish the message again with `update=True` and `media` once you have it, or with `coming=Coming('photo', failed=True)` when you give up: then it says “Couldn’t load”. If you stop before you know, you need to do nothing: it stops waiting by itself, and a later `media` still replaces it. `coming=False` with an update: no picture will come, only the text counts. With the feature `load` people can tap “Try again”: you get `load` with `a.message_id`. Publish the update and return `c.finish(a)`. If you just return, it is not available any more; an exception means that they can try again.

**A long text you only have the beginning of.** `partial=True` with what you have, without an “…” of your own. Then publish the message again with `update=True` and the whole text: it is complete in the same place, with no second notification. With the feature `load` you get `load` with `a.message_id` when someone opens the chat: get that text first, publish it and return `c.finish(a)`. A text may have up to 100,000 characters: what one message can't hold goes on in others right below it, which go along with every update, `recall` and `remove`.

**A translation your app already has.** `translation={'language': 'en', 'text': '…'}`: the language is the one it is translated into (`en`, `fr`, `zh-Hans`, …), not that of the message. Whoever reads in that language sees it in place of the original, and can show the original. Give only the words of this message, up to 16,000 characters, without a quote and without your app’s “Translated by …”. If your app doesn’t say the language, or has no translation, leave it out, and don’t make your app fetch one. If it comes later, publish the message again with `update=True`, the same `text` and `translation`: nothing rings and nothing becomes unread. An update with the same `text` and no `translation` keeps it, a new `text` ends it. A message whose text is longer than 3,000 characters goes without. `'translation' in Connector.publish.__kwdefaults__` tells whether your `connector.py` knows it; a bridge that doesn’t gets the message without it.

**Messages that disappear.** `c.publish(…, expires=86400)`: it goes from every device that many seconds after it was read. Once your app knows the end, because it was read there for instance, publish it again with `update=True`, `expires=` and `expires_at_ms=`. The earliest end counts. Your own side has to delete too: a message that has ended is not taken again, even if you publish it.

- Ask `c.can_expire()` each time before you publish one. It is `True` only when every connected device takes it away at its end. While it is `False`, publish that there is a message and leave out its words: a device that can't do it gets nothing of a message with `expires`.
- Give the chat the feature `read`. When the person reads it on one device, the others then learn its end, and you get `read`.
- `c.thread(…, expires=86400)`: what the person writes there carries it too, and its time runs from your `finish(a, 'sent')`. Publish their message with `expires=` like any other. `expires=None` or leaving it out: messages stay.
- Nothing of such a message stays in the files on this computer once the devices have it. For other messages, `forget=True` does that for the sending profile. The bridge’s own queue keeps them encrypted, for devices you connect later.

**Read in your app.** `c.read(thread_id, message_id)`: everything up to this message counts as read in SZ Chat too, and its notification goes.

**Who is writing.** `c.typing(thread, name='Lena')` while someone writes in your app, `c.typing(thread, 'voice')` while they record, `c.typing(thread, 'none')` when they stop. Say it again every few seconds. With the feature `typing` on a chat you also get it of the person: an action `typing` with `text` `'text'` or `'voice'`, again about every five seconds, and once with `on=False`. There is nothing to finish. You get none if the person doesn't share when they write.

**Stickers and animated pictures.** `Media.of('/pictures/wave.gif', sticker=True)`. They show small and without a bubble, and GIF and animated WebP play. Those up to 2 MB are fetched as soon as they come on screen: `give` the file as the app has it, not converted.

**Links, mini apps, places, contacts.** `Card(title, kind, description=, site=, url=, open=, picture=)`, with `kind` one of `link`, `app`, `place`, `contact`, `record` (a saved piece of a chat) and `other`.

```python
from connector import Card
c.icon('/pictures/icon.png', scheme='demoapp')
c.publish('room-7', 'msg-3', thread='Support', sender='Ada', group=True,
          card=Card('How to tidy a desk', description='Ten small steps.', site='Desk News',
                    url='https://news.example.com/desk', picture='/pictures/desk.jpg'))
```

- Give `text` only if the person wrote something with it; give it again in an update. Without it, apps that know no cards show the title and the address, with the picture. `older='🧧 Red packet'` puts other words in place of the title there; apps that know cards never show them.
- `site` is the name of the site. If there is none, give your app’s word for the kind, such as “Mini app”.
- `url` is a public `https` address. Any other one, such as `http`, is shown as text above the card. The person sees the server’s name, so give the real address, not one of your own.
- `open` is for what has no web address: a link that opens it in the app, beginning with the `scheme` you gave with `icon`. The person sees “Open in” and the app’s name. If a link can only start the app, give just `demoapp://`: then it says “Open” and the app’s name. Don’t give `open` together with `resolve`. Schemes of the system, such as `tel`, are refused.
- `picture` is made small like any preview. Texts that are too long are cut.
- You learn the address or the picture later: publish the same message with `update=True` and the card. What you leave out stays, but for `text` and `resolve`: give those again. A photo you sent before, with words, can become a card this way; nobody is notified.
- You only know the address by looking for it: `resolve=True`. When the person wants it you get `resolve` with `a.message_id`. Publish the update and return `c.finish(a)`. If you just return, the person is told that the link is not available; an exception means that they can try again. They wait up to two minutes, and a second tap in that time asks you nothing.

**Contacts.** SZ Chat’s Contacts page has a tab for each linked app. It shows the people you have a chat of two with, until you give the app’s own list:

```python
c.contacts([Member('ada', 'Ada', chat='dm-ada'), Member('bo', 'Bo', start=True)])
```

- Give the whole list after each start and when it changed, up to 5,000 people; only the differences travel. If the app tells you single changes: `complete=False, left=['ada']`.
- `start=True`: there is no chat yet and the app lets one write to them. When somebody taps “Message” you get `start` with the contact’s ID in `a.message_id`. Publish an empty `thread`, give the contact again with its `chat`, and return. Nobody is told anything before the first message. If it can’t be done, return `c.finish(a, 'gone')`.
- IDs stay the same while somebody is a contact. Use the ID they have as a member of a group only if it is surely the same person.
- Pictures are welcome, not required: without one their initials show. Don’t fetch hundreds for this.
- No chat can have the ID `contacts`.

**When your app needs the person.** Signed out over there, or a confirmation waits on their phone:

```python
c.needs_you('signin-7', title='Example needs you to sign in again',
            text='Tap to open Example, then confirm there. Until then no messages come in or go out.',
            text_desktop='Confirm on your phone. Until then no messages come in or go out.', open='example://')
...
c.needs_you_done('signin-7')
```

They get a notification at once, muted or not, and find it above their chats until it is done. Reminders after 30 minutes and 4 hours come by themselves. `open` is the scheme of the app and nothing more; `chat=` instead of it names a chat of yours that has more, a code to scan for instance. One request at a time: a new ID replaces the last one. After a restart say again what holds now; the same twice sends nothing. Both return `False` while the bridge that runs doesn't know them. For devices that don't either, publish what they need as a message with `for_older=True`.

**Whether messages come in.** `c.link('ok', checked=ms)`, `c.link('starting')`, `c.link('down', since=ms)`: at every change, and with `ok` and `starting` again about once a minute, only while the part that does the work is alive. SZ Chat shows that nothing comes in after five minutes without a word since `ok`, or two minutes without a sign of life since `starting`; a message, picture or file you give is one too, asking for replies is not. `checked` is when you last really looked over there. SZ Chat shows it on the app's tab. It is never kept: say it again after a restart. `'link' in connector.FEATURES` tells whether it is there, `'long_text'` whether a text may have `bridge.LONGEST` characters.

**What you get back.** `a.kind` is `message`, `react`, `recall`, `edit`, `read`, `fetch`, `resolve`, `load`, `contact`, `accept`, `decline`, `start`, `typing` or `needs_you_tap`. `a.message_id` is the message it is about, for a `message` the one it quotes.

- `needs_you_tap`: the person wants to do now what `needs_you` asked for; `a.message_id` is its ID. Ask over there once more if the last request has run out.
- `react`: with `a.on` false `a.emoji` is empty. Take back the reaction the person had given, whichever it was.
- `read` comes each time the person opens the chat, also when nothing was unread. Handle it as often as it comes.
- `contact`, with the feature `contact`: the person looks at the page of whom `a.thread_id` is with. If you have a better picture of them now, or know more, publish the chat again. Nobody waits for an answer: until it comes, the page shows what is there. It comes at most every ten minutes per chat, so ask your app less often if that costs something. For a group that has the feature it means that the list of its members is open: give the members again if you know more of them now.
- Actions of one chat come in order, one at a time. Other chats go on meanwhile.
- Returning without `finish` means sent, for `fetch`, `resolve` and `load` not available. An exception means failed. Use `'submitted'` if the app took the message without confirming it, `'expired'` if the chat is gone, and `c.later(a)` when nothing of it was done yet: you get the action again within 90 seconds, for up to 24 hours. While you are signed out over there, answer every message with `later`: it waits with a clock and goes out by itself after the sign-in.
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

HTTP 204 on an event means durable queue admission or a duplicate. `run.py` keeps sealed events for devices that connect later. `bridge.py serve` passes on text and conversations only; photos show as `Photo`. The receiver clears the sealed payload after local Friends outbox acceptance and keeps a keyed receipt for eight days. Unsent events stay queued. Limits of `bridge.py serve` are 4,096 pending events and 100,000 total pending events plus receipts. HTTP 503 signals temporary backpressure. Use `bridge.py pending` with the same source, state and key to count pending events.

## Offline verification

Run `python3 -B -m unittest test_bridge test_source_api` from `plugins`. With isolated desktop QA binaries, run `python3 -B test_pipeline.py --bin "$QA_BIN"` for a local Friends round trip. Run `python3 -B test_archive.py --bin "$QA_BIN"` for an API import across multiple pages, including search and a simulated upstream receipt. The optional `--android` test requires the [dedicated synthetic AVD and fixture APKs](android-source/README.md#synthetic-verification). No personal account or live OpenRouter request is needed.

## Going back to an earlier bridge

An earlier bridge cannot read messages that this one stored with cards, usernames, stickers or pictures on their way. Stop `run.py` and your connector, then:

```sh
python3 -B go_back.py --base ~/.sz-example
```

It takes out what the earlier bridge does not know and keeps the words and pictures. A copy of the queue stays beside it. Then start the earlier `run.py`.
