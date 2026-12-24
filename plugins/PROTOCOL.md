# Linked apps: protocol 1

What a source, the shared library and the clients agree on. `README.md` explains how to run a bridge.

## Connection code

A source shows a QR code holding exactly this text, with percent-encoded values:

    szchat://connect?v=1&id=<friends id>&source=<source id>&name=<app name>&code=<32 lowercase hex>&key=<identity key>

- `id`: Friends ID of the source's dedicated profile. `source`: slug as in the README. `name`: up to 80 characters.
- `code`: 128 random bits, valid for 10 minutes and for one connection. It proves that the person scanned this screen.
- `key`: the identity key of the source's profile, in the form friend links use. Only the holder of that key can answer, so
  nobody else, the Friends host included, can take the place of the source.
- `endpoint` (required with `relay` or `direct`, else absent): 43 characters base64url, like `key`. The network address of the
  source's profile, which `relay` and `direct` lead to. It decides nothing: `key` alone decides who answers.
- `relay` (optional): the relay the source is reachable through, an `https://` address up to 200 characters.
- `direct` (optional): up to 6 addresses `ip:port` (IPv6 in brackets), separated by commas: where the source can be reached
  without any server. Hints only: `key` decides who answers. The client tries them and the relay at the same time as the
  Friends host, so connecting works while any one of the three does. Never logged or shown.
- Unknown `v`, missing, repeated or other fields: refuse. Never treat a connection code as an ordinary friend request.

Client: scan → ask "Connect <name>?" → `plugin_connect`. Nothing is sent before the person confirms.

Source, while a code is shown: accept an incoming request, wait up to 60 s for the pair message with the right code
(compared in constant time), then make that contact a recipient. Wrong, late or missing code: send `kind: "refused"`, then remove the contact.
A running source does the same while no code is shown, so a used or unknown code is refused at once. A device that is already
connected stays connected, whichever code it scans.
Nothing from the app is sent to a contact before its code was checked.

**Devices.** A profile has up to 5 recipients. A new code adds one; it never disconnects another. Every recipient gets every
event and may reply; a new one gets the whole history first. A reply made on one device appears on the others.

Linked devices of one account are one recipient. Connecting on one of them connects them all: the others show the folder
with its conversations, history and unread messages, and may reply, also while the first one is off. Until the first message is
there, and wherever the app is unlinked, the source's contact is neither in the `list` view nor in a notification. Unlinking
closes the folder on that device only; a code scanned there, or "Review and link", opens it again and adds no recipient.
Read messages become read on the other devices once no message of the app is unread on the device that read them.
A device whose app is older than this protocol shows the source as an ordinary chat, with the data line under each message.

## Messages (`SZP2 {json}` as today), additions

| Field | On | Meaning |
|---|---|---|
| `kind: "pair"` | receiver → source | `{kind, source, code, timestamp_ms}`; never displayed |
| `kind: "refused"` | source → receiver | `{kind, source, timestamp_ms}`: the code was not accepted; never displayed |
| `from_me: true` | event | The person wrote it in the other app. Shown on their own side, never unread, no notification |
| `history: true` | event | Import of an older message. Never unread, no notification |
| `group: true` | event | The conversation has several people |

Older clients ignore the new fields. `text` stays required: a photo without text is `[Photo]`, a file is `[File] name`. Whether the source
allows replies stays per event (`can_reply`), and a `from_me` or `history` event may carry it too, so that the newest
message of a conversation decides.

### Conversation record, corrections, own replies

- `kind: "thread"`: `{kind, source, app_name, thread_id, event_id, thread, group, can_reply, timestamp_ms}`. Announces a
  conversation that may have no message yet, and later its new title or `can_reply`. The newest `timestamp_ms` wins. Never
  unread, no notification, not a message. Once a conversation has a record, the record alone decides title, `group` and
  `can_reply`, at the receiver and when the source side checks a reply. A reply targets the newest event, or the
  record's `event_id` while there is no event.
- `update: true` and `rev` (transport time in ms) on an event: replaces text, sender and `thread` of the event with the same
  `event_id`; the highest `rev` wins. Keeps its place, read state and time; no notification. Unknown event: insert it.
- `reply_id` on a `from_me` event: this is the reply the person sent from SZ Chat. The library keeps one message, the reply, and
  sets its status to `sent`. Works in either order of arrival, and also when no result comes.
- Order inside a conversation is the message time, then arrival. Messages can arrive late and belong further up.

`AppSource`: `publish(..., from_me=False, history=False, group=False, update=False, reply_id=None)` and
`thread(thread_id, title=, group=False, can_reply=False)`, which returns the ID that a reply may target. Sending an
unchanged record again does nothing.

## Shared library calls (capability `chat.plugins2`)

- `plugin_connect {friends_id, source, name, code, key, endpoint?, relay?, direct?: [string]}` → `{status: "requested"}`. The last
  three as in the code, `direct` as a list. Malformed ones refuse the call with `invalid_field`; an address that can't be used
  from here is skipped. The library keeps them, and finds the source there later too when nothing else reaches it, while the app
  is open. Sends the friend request, remembers the connection for 10 minutes, sends the pair message once the friend is accepted, and links the app by itself when that
  peer's first event with that source arrives. Survives a restart. Calling it again replaces the pending one.
- `plugin_connections {}` → `{connections: [{source, name, status: "requested"|"accepted"|"connected"|"refused"|"expired",
  peer_id?, app_id?}]}`. `peer_id` as soon as the contact is known: clients leave that contact out of their ordinary chats from
  then on. `app_id` once connected: the folder to open.
- `plugin_source {again?: true}` → `{endpoint, relay, direct: [string]}`: what a source puts in its code (`relay` null without one,
  `{}` when this device has no endpoint). `again` lets a contact who asked within the last hour ask again. Not for clients.
- `plugin_threads` rows additionally have `ref`, `group`, `outgoing`.
- `plugin_rows {refs: [...]}` (up to 2,000) → `{rows: [thread row + app_id, source, app_name]}`; unknown or unlinked: left out.
- `plugin_history` messages have `outgoing: true` for `from_me` events, with an empty `status`. They come in display order,
  which is not the order of `seq`. `before` is the `seq` of the earliest message shown. Clients keep the given order and never
  compare `seq` to place a message. `plugin_read` takes the highest `seq` among the messages shown.
- A conversation without messages is a normal row: empty `text`, `timestamp_ms` 0, listed after those with messages.

- The `list` view has `plugins_revision` (integer) at the top level. It rises with every change to linked apps, their
  conversations, messages, reply results or connections, and the view is sent again. Clients reload when it differs.
- Rows of the `list` view have `timestamp_ms` (last interaction, integer), so that ordinary and linked chats sort together.
  Group rows already have `updated_at`.

## Chats in folders

`ref = "app:<app_id>:<thread_id>"`. Folder `chat_ids` accept it when the app is linked and the thread exists. A
conversation is always in its app's folder and can be in any number of other folders too. Unlinking hides it everywhere and keeps the
membership, so linking again restores it. The contact of an app connected by a code is never in the `list` view, and never
notifies while the app is unlinked. Refs are never offered to Assistant or its agents, not through a folder grant either.
In every list outside its own app folder a linked chat shows the app's icon; tapping opens the linked conversation.

## Icon

The connector supplies it (`app` below). Without one, clients draw the first letter of the app's name on a disc. No client has an icon, a name or
a rule of its own for any particular app.

## Scanner

One button in the top bar of every screen, labelled "Scan QR code". It understands a connection code, a Friends ID, and
an `https` link (shows the whole address, then Open or Copy). Anything else: "SZ Chat can't use this code." with Copy.

## Codes from the running source

`run.py` makes codes while it keeps delivering, at the bridge's address (`127.0.0.1:38473`, or `--host` and `--port` of
`run.py`). Plain HTTP with JSON answers and no request body.

- `Authorization: Bearer <43 characters>`: the content of `<base>/codes.key` (mode 600, made by `run.py` or `connect.py`). It makes
  codes and manages devices, and can't publish or read messages. The bridge's own key can't make codes here.
- `Host` is an IP address with the port. A name is refused, and so is a request with `Origin`.
- Whoever gets a code can read every conversation of the app: the program that offers codes to people is responsible for the
  sign-in in front of it. No link, code or key goes into a log.
- Errors have `{error}`: `bad_request` 400, `unauthorized` 401, `not_found` 404, `too_many_devices` 409, `too_many_codes` 429,
  `not_ready` 503 (the source has no address yet, or its helper is starting: try again).

`source_api.Codes(codes_key, host=, port=)` makes these calls.

| Call | Answer |
|---|---|
| `POST /v1/codes` | `{id, link, svg, rows, expires_at_ms}`. `rows`: the QR code as strings of `0` and `1` (dark), without its quiet zone. A new code; an unused earlier one stops working. At most 10 an hour |
| `GET /v1/codes/<id>` | `{state: "waiting"|"connected"|"refused"|"expired", device?}`, never the link again. `refused`: the last answer had a wrong code; this one still works until it expires |
| `GET /v1/devices` | `{devices: [{id, name, connected_at_ms, last_seen_ms}]}` |
| `DELETE /v1/devices/<id>` | Removes that device: it gets nothing more |

# Linked chats are ordinary chats (added 2026-12-24)

A client sees a connector and chats. A linked chat, private or group, uses the ordinary list row, chat screen, menus and
calls. Everything here is additive: apps and connectors that know nothing of it work as before.

## Client: ordinary calls that take a linked chat

The helper announces `chats.linked`. A client that announces `chats.linked` too gets linked chats in its `list` view; to
any other client the view stays as it was. A linked chat's `conversation_id` is its `ref`, `app:<app_id>:<thread_id>`
(up to 256 characters). A group is a conversation here too: never `group_id`, never the `group_conversation` view.

| Call | With a linked chat |
|---|---|
| `open_conversation {conversation_id, message_id?}`, `subscribe {view: "conversation"|"conversation_preview"}` | The ordinary `conversation` view. Only `open_conversation` marks it read |
| `load_earlier`, `unsubscribe`, `set_focus` | As today. `load_earlier` on the `list` subscription brings older linked chats while it says `more_linked: true` |
| `send_message {conversation_id, text, client_token, attachments?, quote_item_id?}`, `send_files` | As today. The ordinary `> quote` form of `text` is understood; `quote_item_id` names the exact message. "@Name" in `text` mentions that member; a client may also send `mentions`, which is ignored |
| `retry_item {item_id}`, `cancel_message {message_id}` | As today, offered in the item's `actions` |
| `accept_offer`, `cancel_transfer {transfer_id}` | Get a photo or file, stop getting it |
| `search_messages` | One chat with its ref, one app with `app_id`, or all chats. Hits have the ref as `conversation_id`, `app` and `timestamp_ms` |
| `delete_history {conversation_id}` | Deletes the chat here. A new message brings it back, without the old ones |

New calls, for linked chats:

- `conversation_members {conversation_id, offset}` → `{members: [{id, name, self, avatar}], more}`, 100 at a time.
- `person {conversation_id, member_id?}` → `{name, group_name?, self, avatar, username?, phone?, conversation_id?}`: the profile of a member, or without
  `member_id` of the other person in a chat of two. `username` and `phone` only when the source gave them; `conversation_id` is the chat of two with
  them when there is one here. Clients open it from the member list, from a sender's name or picture in a group and from the title of a chat of two: large
  picture, name, `Username` and `Phone` with Copy on each, and Message where there is a `conversation_id`. A field that is missing has no row and no
  placeholder. (Next version: a library without the call answers `unknown_command`, then members can't be tapped.)
- `react {conversation_id, item_id, emoji}` (`""` takes it back), `recall_message {conversation_id, item_id}`,
  `edit_message {conversation_id, item_id, text}`.
- `delete_message_here {conversation_id, item_id}`, `set_muted {conversation_id, muted}`.
- `mark_read {conversation_id}`: read without opening. Read and muted hold on all devices of the account.

A chat whose app is not linked answers `not_found`. A call its chat has no feature for answers `unavailable`.

**Private chats of SZ Chat itself** (from a client that announces `chats.linked`) take these too, with their own `conversation_id`:

- `send_message` with `quote_item_id`. The item then has `quote: {item_id, text, sender}` on both sides and on the person's other devices;
  `item_id` is null when that message is not here. `text` still holds the ordinary `> quote` form, and a message without the
  exact quote (from an older app) has only that.
- `mark_read`, `set_muted` (holds on all devices of the account) and `delete_message_here` (this device only).
- `muted` and `unread_count` on the list row, `muted` in the conversation view.

**Reactions, edit and take back there** use the same calls and fields as in a linked chat: `react`, `recall_message`, `edit_message`,
`reactions`, `edited: true`, the actions `recall_message` and `edit_message` on own messages, and an `event` in place of a message that was taken back.

- The conversation view has `features: ["react", "recall", "edit"]` only while every device of the other person takes them. Otherwise there is no
  `features`, the actions are missing and the calls answer `unavailable`; what was changed before stays as it is. The other features of a private chat
  (`send`, `photo`, `file`, `voice`, `quote`) are never listed: they are always there.
- Only one's own messages and delivered files can be taken back, and only one's own words edited; anything else answers `not_allowed`, or `stale` when it is too late or too early.
- A change keeps the message's place and time, and a reaction or an edit also the unread count and the notifications. A message taken back before it was read no longer
  counts as unread, in private chats, groups and linked chats and on all of the person's devices, and its notification goes away.
- Everything reaches all devices of both people, also those that sleep now. A file saved outside SZ Chat stays where it was saved.
- Between helpers a change is a MESSAGE with the field CHANGE (62): what it is (1 reaction, 2 edit, 3 take back), the message's ID (16 bytes) and the time in
  milliseconds (8 bytes); TEXT holds the emoji (empty: none) or the new words. The newest time wins, and a message taken back stays so. It goes only to a
  device that set capability bit 22, because an older one would show it as a message.

**In SZ Chat's own groups** the same three work with the same calls: `conversation_id` is `group:<group_id>` or the bare `group_id`, `item_id` the message's `history_id`.

- The `group_conversation` view has `features: ["react", "recall", "edit"]` only while every member who joined takes them; otherwise the field is missing and the calls answer `unavailable`.
- Each of its `messages` has `kind`: `message`, with `reactions`, `edited` and `actions` as in any chat, or `event` for one that was taken back. Its `text` and `label` say so;
  draw it as any `event` row.
- Between helpers these are the group events `change` (signed by its author and passed on by the creator, in a group the creator distributes) and `changes`, by which the creator
  tells the members whether all of them take changes. They go only to a device that set capability bit 23.

**What to ask first**: the action `recall_message` has `confirm {title, body, confirm_label, cancel_label, destructive}`. Show it as it is: a file's body says something
different from a message's.

**Events** have `label`, the same as `text`.

**Notifications of a message taken back**: `szchat.withdraw` with `keys` takes away only the notifications with those `key`s; `left` holds the requests that still stand in that
`thread`, for a client that shows one notification for the whole chat: draw it again from `left`, silently, and only if it is still showing. Without `keys` the whole thread goes, as before.

**Previews from a phone**: each entry of `files` and `attachments` may have `preview`, the absolute path of a baseline JPEG (not progressive) made by the app, at most
512 pixels a side and 512 KiB. The other side sees it before the file arrives. One that does not fit is left out; the file goes all the same.

**Own files**: a file sent from this device has its path in `file.path` too, in private and linked chats, for as long as that file is still there as it was sent
(same size, same modification time). Moved, deleted or changed: `path` is null, and the preview remains. A Mac sends the person's own file, so nothing is to be done there. A phone app
that sends a copy keeps that copy:

- Put it at `Outgoing/<a folder of its own>/<name>` in the helper's home, finish writing it before `send_files` or `send_message`, and then neither change, move nor delete it. A copy in a
  cache or temporary folder is shown only until it is cleaned away.
- After an app update the home may lie elsewhere; copies under `Outgoing/` are found again there. `path` always names the current place: do not store it.
- The helper deletes such a copy, and its folder, when the message is taken back or its chat is deleted. It touches nothing outside `Outgoing/`.

**Your ID**: in the `profile` view `id.state` is `waiting` with an `id.note` to show while the relay has not given this new ID yet; it becomes `reserved` by itself.
**Joining**: after a minute without an answer the `join` view (`state: "waiting"`) has `hint`, a line to show below `message`.

**List row**: the ordinary fields (`conversation_id`, `title`, `subtitle`, `time_label`, `timestamp_ms`, `avatar`, `unread`,
`blocked: false`, `waiting: null`, `accessibility_label`, `drop_label` where files can be sent), and `unread_count`, `muted`,
`mentioned`, `group`, `can_send` (offer it as a target for forwarding), `app: {id, name, source, icon}`. `icon` is a picture's
path or null. The newest 300 chats are listed, and older ones that are unread or in a folder.

**Conversation view**: the ordinary fields (`conversation_id`, `header`, `items`, `composer`, `has_earlier`, `has_later`,
`highlight_item_id`, `request: null`), and `group`, `member_count`, `muted`, `app` as on the row, and `features`: any of
`send`, `photo`, `file`, `voice` (each can be sent), `quote`, `members`, `mention`, `react`, `recall`, `edit`. Show the ordinary control for
a feature in the list, and nothing for one that is not. In SZ Chat's own private chats, `features` only ever holds `react`, `recall` and `edit`; its groups the same, while every member takes them.
`composer.visible` is false where one can't write.

**Items**: the ordinary `day`, `event`, `message` and `transfer`. "Mei added Leo" and a recalled message are `event`. In addition:

- `sender`, `sender_id`, `sender_avatar` on incoming items of a group.
- `quote: {text, sender, item_id}` (`sender` may be empty, `item_id` null when that message is not here). `text` holds the ordinary `> quote` form too, so a client that
  already draws that form needs nothing.
- `reactions: [{emoji, count, mine}]`, `edited: true`, `mentioned: true`.
- `status` on own messages: `{state: "sending", label: "Sending…"}`, `{state: "delivered", label: "Sent"}`,
  `{state: "failed", label: "Not sent"}` with the action `retry_item`.
- A photo, file or voice note is a `transfer` with the ordinary `file`, `thumbnail`, `state`, `progress`, `actions` and paths, and
  `caption`, `media: "photo"|"video"|"voice"|"file"`, `duration_ms`. Not here yet: `state: "waiting_for_you"` with the action
  `accept_offer`, labelled "Download". A photo or video always has `thumbnail: {path, width, height}`; `path` is `""` while no picture is here.
  Files are under `received/` (own ones where they were, or `Outgoing/`), pictures and icons under `thumbnails/`, in the helper's home. New photos and voice notes up to 10 MB come by themselves when the chat is open.
- Own messages may have the actions `recall_message` and `edit_message`, only while the connector allows them.

**Notifications** have `thread` and `conversation_id` = the ref, the chat's name as title and, in a group, "sender: text". Read state is shared
between the devices of one account, chat by chat. Pins, drafts and folders are kept by the client as for any chat, by `conversation_id`.

**Friend requests** from an app are ordinary friend requests, in the same place, with the same controls and notification.

- Row in the `list` view: the ordinary request row (`waiting: {kind: "request", label}`, `request_direction: "incoming"`, `title`, `subtitle`, `avatar`,
  `timestamp_ms`) and `app: {id, name, source, icon}`: show the app's icon on it. `conversation_id` is `request:<app_id>:<request_id>` (up to 256 characters).
- `open_conversation` with that id gives the ordinary view with the `request` card: `direction`, `avatar`, `title`, `subtitle` (names the app), `text` (their
  greeting, may be empty), `actions`, `footnote`, `error`, no comparison code. `composer.visible` is false.
- `accept_request {conversation_id}`, `decline_request {conversation_id}`, as offered in `actions`; there is no decline where the app has none. While the
  app is being asked, `actions` is empty and `busy` is true. If it fails, `error` says so and the actions are back.
  When the app may have done it but could not tell, `error` says to check there first. The list row has the same text as `subtitle`. Show both as they are.
- Once accepted, the row goes on all devices of the account and the open view gets `open_conversation_id`: the chat to open.
- Notification: `kind: "request"`, `conversation_id` and `thread` the request's id, the person's name as title; the body names the app.

**Dropped by clients**: `plugin_threads`, `plugin_rows`, `plugin_history`, `plugin_read`, `plugin_reply` and the screens on them. **Kept**: `plugin_apps`
(its rows gain `icon`), `plugin_link`, `plugin_connect`, `plugin_connections`, `plugins_revision`.

## Connector: what may travel

All in `SZP2 {json}` as above, a whole message up to 32 KiB. New **fields** may go to every app. New **kinds** go only where `plugin_requests`
answers `level: 2`, because an older app would show them as text. Pictures in a frame are base64 JPEG, PNG or WebP. Member, media and
picture ids: `media.id` and `picture` are 32 lowercase hex, member ids `[A-Za-z0-9._-]{1,128}`.

Source → app, fields:

| Field | On | Meaning |
|---|---|---|
| `features: [string]` | thread | What the person can do there: `photo`, `file`, `voice`, `quote`, `mention`, `react`, `recall`, `edit`, `read`. `can_reply` decides text. Absent: text only |
| `picture` | thread | The chat's picture. Another picture has another id |
| `member_count` | thread | |
| `person {username?, phone?}` | thread | In a chat of two: the other person's. Same limits as for a member |
| `sender_id` | event | The member who wrote it |
| `media {id, name, size, kind, mime?, width?, height?, duration_ms?, preview?, has_preview?, caption?}` | event | `kind`: `photo`, `video`, `voice`, `file`. `preview` up to 12 KiB before base64, never on `history`: `has_preview: true` there. `caption: false` when `text` is only the `[Photo]` or `[File] name` that older apps need |
| `media.sticker: true` | event | With `kind: photo`: a sticker or an animated picture. Apps that know it draw it without a bubble, small (about 160 dp), and play GIF or animated WebP; the others show it as a photo. `text` stays `[Sticker]` with `caption: false` |
| `quote {event_id?, sender?, text?}` | event | `text` up to 240 characters |
| `mentions: [{id, name}]`, `mentions_me: true` | event | `text` holds `@name` |
| `notice: true` | event | About the chat, not by a person: "Mei added Leo". Never unread |
| `edited: true` | event with `update` and `rev` | A person changed it |
| `recalled: true` | event with `update` and `rev` | A person took it back. `text` says so for older apps, which then lose the old text too. With `history: true` it was taken back before the import |

Source → app, kinds:

- `members {source, thread_id, event_id, timestamp_ms, members: [{id, name, picture?, me?, left?, username?, phone?, chat?}]}`, up to 100: changes per
  member, newest `timestamp_ms` wins. `username` up to 64 characters and `phone` up to 32, as the person themself could show or dial them; `chat` is the `thread_id` of
  the chat of two with them.
- `reactions {source, thread_id, event_id, rev, reactions: [{emoji, count, by?: [{id, name}], me?}]}`: all of that message's reactions, highest `rev` wins.
- `app {source, app_name, event_id, icon, timestamp_ms}`: the app's icon, up to 16 KiB before base64.
- `request {source, app_name, event_id, name, picture?, text, state: "waiting"|"accepted"|"declined"|"expired", can_decline?, thread_id?, rev, timestamp_ms}`: someone
  asks to become a contact. `event_id` is the request's stable id; highest `rev` wins; `text` is their greeting, up to 500 characters; `thread_id` once
  accepted. Requests from before the import: send only those still waiting.
- `media`: the answer to a `fetch`. Only the library writes it.

App → source: `reply` as today with `media`, `quote {event_id}`, `mentions`; `action`; `hello {source, level, timestamp_ms}`. The library writes and
reads them, the source sees them as rows.

Previews and pictures are asked for only when they come on screen, originals when someone wants them. So importing old messages sends text only.

**Library calls for the source's profile**

- `plugin_requests {peer_id, source}` → `{level, replies: [...]}`. `level` absent or 1: an app without this chapter. Rows without new fields are exactly as
  before. Every row has `source`, `reply_id`, `thread_id`, `event_id`, `text`, `timestamp_ms`, and is listed until its result was sent:
  - no `action`: a message, with `media {kind, name, mime, size, duration_ms?, path}`, `quote {event_id}`, `mentions`. With `media`, `text` is the caption
    and may be empty; the row appears once the file is complete at `path`.
  - `action: "react"` with `emoji`, `on`; `"recall"`; `"edit"` with `text`; `"read"`: they mean the message `event_id`, or `target_reply_id` for one sent from
    here whose event the app does not know yet.
  - `action: "accept"` or `"decline"`: `event_id` is the request, `thread_id` is `requests`. Result `sent` or `failed`, and the `request` again with its new state.
    `submitted`: done, but the outcome could not be seen. The person is told to check in the app before trying again; a later `request` with its state clears that.
  - `action: "fetch"` with `media_id`, `part: "original"|"preview"`. For a picture `part` is `original` and `event_id` is empty.
- Up to 256 rows. Results as before, with the row's `event_id`, which may be empty: they are matched by `reply_id`. An edited or recalled own message changes
  in the app with its next event (`from_me`, `reply_id`, `update`, `edited` or `recalled`). `media.size` 0 means unknown. `gone` for a fetch whose file no longer exists. A `read` or `fetch` that is done needs no other result than `sent`.
- `plugin_media_done {peer_id, reply_id}`: the source has copied the file at `path`; it is deleted.
- `plugin_media_send {peer_id, source, media_id, part, reply_id, path}` → `{}`: answers a fetch with a local file. Resumable; the same `reply_id` never sends twice.
  It is also the fetch's result. `plugin_media_state {peer_id, reply_id}` → `{state: "sending"|"done"|"failed"}`: keep the file while `sending`.
- `plugin_send {peer_id, items: [{text, client_token}]}` (up to 64) → `{accepted}`: like that many `send_message`, in one step.

An answer waits up to 24 hours for its source. The Python calls are described in `README.md`.
