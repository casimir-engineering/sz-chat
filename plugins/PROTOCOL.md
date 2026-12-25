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

Older clients ignore the new fields. `text` stays required: a photo without text is `Photo`, a file is its name (`[Photo]` and `[File] name` until December 2026; libraries from then on show those without the brackets, also in quotes and search). Whether the source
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
notifies while the app is unlinked. The Assistant in the app gets refs only after the person said yes to linked apps (asked once, also when "All chats" was chosen before); after "Not these" no ref and no name reaches the model. It sends into a linked chat, or marks one as read, only after a card. Agents outside the app never get refs, not through a folder grant either.
In every list outside its own app folder a linked chat shows the app's icon; tapping opens the linked conversation.

### Folders on every device of the person

- Folders, their order, their chats and pictures are the same on all of the person's devices. Friends never get any of it.
- The `list` view has `folders_revision` (integer) at the top level. Read `chat_folders` again when it differs: a folder
  may have been changed on another device. Without the field (older helper) there are no pictures and nothing is shared.
- A chat that has not arrived on this device yet is added to its folder by itself when it does.

### Folders inside folders

Helper capability `chat.folders.nested`. Without it folders are flat, and nothing below exists.

- Each folder of `chat_folders`, and of every answer with folders, may have `parent_id`, the folder it is in (absent: at the
  top), and has `all_chat_ids`: its chats and those of every folder below it, each once. Unread, newest message, muted and
  search go by `all_chat_ids`; `chat_ids` stays what is directly in the folder, for editing. An open folder shows its
  subfolders on top and below them only its own `chat_ids`.
- Every folder in the answer is followed by what is in it, siblings in the person's order.
- `chat_folders_apply`: `create` takes `parent_id`. `{"op":"place","folder_id","parent_id"?,"index"?}` puts a folder, with
  what is in it, into another one (no `parent_id`: to the top) and to a position among those there (counted without the
  folder itself; absent: last). `move` changes only the position in the folder it is in. `delete` moves the folders inside
  one level up. `{"op":"restore","folder_id"}` brings back one of the last 8 folders deleted on this device, with the same
  ID, chats, picture, position and the folders that were in it and were not moved since.
- Errors with an `error.message` for the person: `folder_loop` (into itself or a folder inside it), `name_taken`
  (`folder_id`: which one has the name; a name is there once in all, not once per parent), `not_found` (`field`: `parent_id` or
  `folder_id`).
- `"subfolders": true` in `assistant_prepare` and `assistant_plan`: the proposed actions may be `create` with `parent_id`, and
  `place`. Send it only when the review says both in words. What an assistant may read does not grow: a folder allowed to it
  means the chats directly in it.
- Between the person's devices, where a folder is goes as a record of its own, the setting `fo/in/<folder id>` =
  `{"in": <parent id or null>, "at": <ms>}`. Helpers before this keep it unread and never write it, so what is changed there
  leaves the parents alone. When moves made apart close a loop, the first one stands and the folder of the last one
  goes to the top, the same on every device. What was in a folder that is gone is where that folder was.

### Folders in a linked app's tab

Helper capability `chat.folders.tabs`. Without it nothing below exists: don't send `tab`, and offer no tab as a place.

- A folder that is in no other folder may have `tab`: where the person put it. `"chats"`, or the `app_id` of an app that is linked here.
  Without `tab` they never said: then the app decides by the chats in it. A folder inside another one has no `tab`; it goes with that one.
- `chat_folders_apply`: `create` and `place` take `tab`, `"chats"` or an `app_id`, and then no `parent_id`.
  `{"op":"place","folder_id","tab"}` puts a folder there, with what is in it, also out of another folder. `place` without `tab`
  and without `parent_id` leaves the tab of a folder that is at the top already as it is, so it can still change the position alone; one that
  comes out of another folder has none then, so send `tab` for that. `index` counts among all folders at the top, whichever
  tab they are in.
- Errors: `not_found` (`field`: `tab`) for an app that is not linked here; `invalid_field` for `tab` together with `parent_id`.
- `delete`: the folders in it are where it was, in the same tab. `restore` and undo bring the tab back.
- An app is unlinked: its folders say `"chats"` until it is linked again, also from another place (the same `source`), as long as only
  one link of it is here. So with a second link of the same app, the folders of the first are in the tab of the second once the first
  is unlinked. If two links were there when a folder was put into the tab, it waits in Chats for that very link.
- Ask for the folders again when `plugins_revision` or `folders_revision` changes. An app whose tab the person hid counts as unlinked
  for drawing: show its folders in Chats.
- The Assistant can neither see nor choose a tab.
- Between the person's devices it is in the record of the place, `fo/in/<folder id>`: `in` is then `"chats"` or
  `"app-<name of the link>/<source>"`; without `/<source>` when two links of that app were there. A helper before this takes it for a
  folder that is gone: there the folder is at the top, and it writes nothing of its own unless the person moves the folder.

### Muted folders

Helper capability `chat.folders.mute`. Without it nothing below exists: offer nothing.

- `set_folder_muted {folder_id, muted, until_ms?}`, answer `{}`; `until_ms` as for `set_muted`. Errors: `not_found` (`folder_id`),
  `invalid_field` (`muted`, `until_ms`). No `revision`, and Undo of the folders leaves it alone.
- A chat muted itself is quiet. Otherwise one the person set to always notify notifies. Otherwise it is quiet when it is in
  a folder and every folder it is directly in is muted, itself or by a folder around it. Tabs are no folders here. A chat added
  later is quiet too, and unmuting the folder brings back what was before.
- Rows of `chat_folders`: `muted` (the folder itself), `muted_until_ms` (if that ends), `muted_in` (the outermost muted folder around
  it). `folders_revision` rises when one is muted, unmuted, or its time is over, on any device.
- Rows and snapshots of chats: `muted` says as before whether the chat is quiet now, for whichever reason, and `muted_until_ms`
  until when (of two mutes the later end; absent: no end). New are `muted_itself`, `muted_itself_until_ms`, `folder_muted` (the ID of the
  outermost muted folder when its folders mute it, also if it is muted itself or always notifies) and `always_notify`.
- `set_muted` with `muted: true` ends "always notify". With `muted: false` the chat is not muted itself, and always notifies
  if its folders are muted. With `"with_folder": true` besides, it does what its folders do. An app that ends a timed mute by itself
  sends that, or the chat would always notify unasked.
- Between the person's devices these are two more names beside the mutes: `lm/` + the first 40 hex digits of
  SHA-256(`"folder\0" + folder ID`), and of SHA-256(`"always\0" + the chat's own name under lm/`); ends under `lu/`. Older helpers keep
  them and pass them on, and go on notifying for the chats of a muted folder.

### Pictures

- `set_folder_picture {folder_id, picture}` for a folder, `{app_id, picture}` for a linked app's tab. Answer `{}`.
- `picture` is the object of `set_picture`: `{"kind":"image","data_base64":…}` or `{"kind":"image","path":…}`, with an
  optional `crop {x,y,side}`. Phones send a finished 256 × 256 JPEG. `{"kind":"none"}` takes the picture away. Errors as for
  `set_picture`, `invalid_field` (`picture.kind`) for any other kind, `not_found` (`folder_id`, `app_id`).
- A folder of `chat_folders` has `avatar {"kind":"image","path":…}` when it has a picture. Without it, draw the folder as before.
- For a linked app the picture replaces `icon` everywhere, for this person only. `plugin_apps` rows have `own_icon` (bool):
  true when the person chose it, so that the screen can offer to go back to the app's own.
- Groups have the same `picture` and `avatar` in `change_group`.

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
| `send_message {conversation_id, text, client_token, attachments?, quote_item_id?}`, `send_files` | As today. The ordinary `> quote` form of `text` is understood; `quote_item_id` names the exact message. "@Name" in `text` mentions that member where the chat has the feature `mention`, otherwise it is only text; `mentions` says whom (below) |
| `retry_item {item_id}`, `cancel_message {message_id}` | As today, offered in the item's `actions` |
| `accept_offer`, `cancel_transfer {transfer_id}` | Get a photo or file, stop getting it |
| `search_messages` | One chat with its ref, one app with `app_id`, or all chats. Hits have the ref as `conversation_id`, `app` and `timestamp_ms`. From library 70 on translations that the chat shows are searched too, and a file with words also by its name |
| `delete_history {conversation_id}` | Deletes the chat here. A new message brings it back, without the old ones |

**Mentions.** `mentions: [{id, name}]` in `send_message` is who the person chose: `id` from `conversation_members`, `name` as it stands after "@" in `text`. Each counts
only while "@name" still stands in the text and the person is a member. For two people with the same name, send them in the order of the text. Every other "@Name" in the text counts too if it is the full
name of exactly one member, the longest first: "@Alice Wong" doesn't mean "Al", and a name that two members have mentions neither. Quoted lines (`>`) and e-mail addresses mention nobody, and "@Alicia" doesn't mean "Al".
In a chat without the feature `mention` the message goes out as text. Earlier libraries ignore `mentions`, so it can always be sent.

New calls, for linked chats:

- The people of a linked app, for a Contacts page. Announced as `contacts.linked`, only to SZ Chat's own apps; others get `not_allowed`.
  - `plugin_contacts {app_id, offset?}` → `{contacts: [{id, name, avatar, conversation_id?, can_start?}], total, more}`, 1,000 at a time in the order of their ids: sort them for the
    person's language. For an app that gave no contact list these are the people of its chats of two, with an `id` that begins with `chat:`. Pictures that aren't here yet aren't fetched.
  - `plugin_contacts {app_id, ids}`, up to 100: only those, and their pictures are fetched. For the rows on the screen; ask again after a change of `plugins_revision`.
  - `person {conversation_id: "app:<app_id>:contacts", member_id: id}` for the ids without `chat:`, as for a member. Without a chat: `can_start: true` (offer "Message"),
    `starting: true` (it is being opened, up to 3 minutes), `error` (a line to show).
  - `start_chat {conversation_id: "app:<app_id>:contacts", member_id}` → `{conversation_id}` when the chat is there, or `{}` when the app was asked: `person` gets a
    `conversation_id` with a later `plugins_revision`. A chat deleted here comes back empty, and the app isn't asked. `unavailable`: not offered.
- **A linked app needs the person** (capability `needs_you`, announced by the app and the library): signed out over there, or something to confirm on their phone.
  - The `list` snapshot has, beside `rows`, `needs_you: [{app_id, app_name, id, rev, title, text, can_tap?, open?, chat?, since_ms, reminder}]`, at most one per linked app; missing when there is
    nothing. Show it at the top of that app's chats, on every device, until it is gone from the list. It can't be dismissed.
  - `title` and `text` are the app's own words, up to 120 and 500 characters, already the right ones for this kind of device: show them as they are, as plain text.
  - `open` (only on phones): the bare scheme of an app, `example://`. A tap opens exactly this and nothing added to it. When nothing answers to it, the app isn't on this phone:
    keep the text on the screen. `chat`: a `conversation_id` to open instead. `can_tap: true`: a tap means
    something, also on a computer, where nothing opens but the app over there asks once more. Without it only the words count, and `needs_you_tap` answers `unavailable`.
  - `needs_you_tap {app_id, event_id}`, `event_id` being the `id` of the row, → `{}` at once: the app over there may ask once more. One tap of the person is exactly one call: neither the app nor the library ever sends it
    again by itself, not after a reconnect either. `stale`: this one is over.
  - The notification has kind `needs_you`, `thread` `needs:<app_id>`, and the row as `needs_you`. It comes once for each `id`, and again when `reminder` goes up (1 after half an hour,
    2 after four hours), also when the chats are muted. The library withdraws it when the request is over. Changed words come without a new one.
    Messages in the chat that `chat` names make no notification of their own meanwhile.
  - A computer that connects later gets only what is open.
- **Things that aren't here yet** (the library says `chat.coming`; the app announces nothing):
  - A message with `coming {kind, state, label, width, height, caption}` is a picture on its way: draw an empty one of that `kind` (`photo`, `video`, `sticker`) in place of `text`. `width` and `height` can
    be null, `caption` is what the person wrote with it. `state` is `waiting`, or `failed` with `label`. It becomes the ordinary `transfer` with the same `item_id`.
  - A message with `partial {state, label}` has only the beginning of its `text`. `label` ("Loading the rest…") goes below it and is no text of a person. When the whole text comes, `partial` is gone. The
    library asks for the rest once, by itself, when the chat is on screen and the chat has the feature `load`.
  - `load_item {conversation_id, item_id}` → `{}`: again, when `actions` has it. `unavailable` has a `message` to show.
  - A `transfer` with `too_big: true` is `failed` for good; `status_label` says what the person can do.
  - Ten minutes after a device showed something waiting, or three after it was asked for, it counts as failed there. What comes later replaces it even then.
  - List, notification and spoken text keep the word ("Photo") or the beginning. No change of this kind notifies anybody.
- **Reactions and the page of a person** (the library says `chat.coming`; the app announces nothing):
  - `reaction_choices` on `conversation`: the emoji one may react with in that chat, as a list in the order to show them, or `"any"`. Missing: the usual six.
  - The answer of `person` has `details: [{label, value}]`, lines about that person that the app over there knows. Show them as they are. Missing: there are none.
  - Opening that page may bring a better picture or more lines a little later, with a new `plugins_revision`. The app asks for nothing. The person whose page it is learns nothing of it.
- **Is the link working?** (capability `link_state`, announced by the app and the library): whether messages of a linked app come in, for a sign on its tab and a line above its chats.
  - The `list` snapshot has, beside `rows`, `link_state: [{app_id, state, since_ms?, cause?, checked_ms?, heard_ms?}]`, at most one per linked app, muted or not.
  - `state`: `ok`; `starting`, for a minute now nothing was heard, or the app over there has been starting for a minute; `down`, nothing comes in, `since_ms` is the last sign of life of the person's computer, or since when the app over there gets nothing, and is missing if nobody knows; `needs_you`, the app has an
    open request (above), `since_ms` is when it began.
  - **A message that just came in counts more than all that:** for two minutes after one that was written within the two minutes before, the state is `ok`, unless the app says later that something is wrong. What is
    fetched from an app's past changes nothing.
  - **What lasts less than a minute is not told:** an app just opened or back in front, a short reconnect, an app over there that starts again. Until then the state is `ok`, without a new `checked_ms`. An app waits for nothing itself.
    `down` stays until something is heard again, or the app was away.
  - `starting` with the cause `looking` ends two minutes after the last sign of life: then it is `ok` or `down`. With the cause `app` it lasts as long as the app over there says so, many minutes if it has much to do, and becomes `down`
    only when that app says it, or when its computer has been silent for two minutes. `since_ms` comes with it too: since when.
  - `cause`, only with `starting` and `down`, and only for a line of text: `looking`, this device looks for the person's computer; `computer`, that computer isn't reached; `app`, the computer is, and the app over there says so. Missing or
    unknown: say nothing about it.
  - **No row: nothing is known here, so show nothing.** That is so without Internet on this device, and on a device that gets these chats through another one of the person's.
  - `checked_ms`, only with `ok`: the app over there was really looked at then. Missing: say no time. The person's computer sends it about once a minute, so it moves on by itself.
  - `heard_ms`: the last sign of life by this device's own clock, or since when it is looked for, renewed at least once a minute while an app is in front. Draw the state as it is, whatever `heard_ms` says: a snapshot from before
    this device slept is replaced within a second or two. An app works out nothing itself and keeps no old state. (Until library 68 an old `heard_ms` was drawn as `starting`; an app that still does shows that for a moment after a pause.)
  - Nobody is notified of any of it.
  - Looked at only while an app with `link_state` is connected and, on a phone, in front: then the library keeps a link to that computer, as with a friend whose chat is open.
- **Messages that disappear** (nothing to announce: the library takes them away itself, on every device).
  - An item has `expires: {after_s, at_ms}`. `at_ms` null: its time runs from when it is read, or for one's own from when the app over there has it. Otherwise it is the end.
  - `conversation` has `expires_s` when what is written there disappears that many seconds after it was read. Missing: messages stay. The library adds it to what is sent.
  - At the end the item is gone from the next snapshot, with its files, reactions, search entry and raw text, and it doesn't come back. No text, no trace, no notification. An app that shows such an item elsewhere, in a full-screen picture for instance, closes that then.
  - Copies made outside the library (a saved photo, a screenshot, a backup, a copy on a device that stays off) are not touched. Never promise otherwise in a text.
- **Notes of the moment**, between the library of the person's computer that runs a source and that of their devices (`chat.notes`): JSON in field 69 of a PING, over a live session only, at most 1,024 bytes,
  and only to a device whose STATUS has the bit `shows` 4. Nothing of it is kept, sent later, put in the mailbox or able to wake a device; the newest counts. An older library reads a plain PING.
  - `{"source": "...", "link": {"state": "ok" | "starting" | "down", "since_ago_ms"?, "checked_ago_ms"?}}`: whether messages come in from the app. Times say how long ago, so that two clocks need not agree.
  - The device joins it with what it knows itself, and the worse of the two counts. `checked_ago_ms` older than five minutes is not shown. When the session is gone for 20 seconds, only what the device knows itself counts.
  - The source says it with `plugin_note {peer_id, source, link: {state, since_ms?, checked_ms?}}`, times by its own clock. The bridge does that for a connector's `link()`; one that said `ok` and then nothing for five minutes counts as `down`, and so does one that said `starting` and then gave no sign of life for two minutes: neither a word nor a message, picture or file.
  - Typing (`chat.typing`): `{"source": "...", "typing": {"thread", "what": "text" | "voice" | "none", "name"?}}`, the same both ways, and never over the relay. The source says it with `plugin_note {peer_id, source, typing}` and reads the
    person's with `plugin_requests`: `typing: [{thread_id, what}]`, the chats they write in now. It counts for 12 seconds, or until the next message from there. Only for a `thread` with the feature `typing`, and only if the person shares when they type.
- **Typing in a linked chat** (`chats.presence`): call `set_typing` there as in any chat. The conversation and its row in the list have `presence` with only `typing`, `label` and `short`; in a group the label says who: "Lena is typing…". Nothing else to do.
- `conversation_members {conversation_id, offset}` → `{members: [{id, name, self, avatar}], more, member_count?}`, 100 at a time. `member_count` (library 66): how many the app says there are, as in the header; it can be more than `members` names.
  The first page also lets the app over there know that somebody looks, at most every ten minutes per group: more members may follow, with a new `plugins_revision`.
- `person {conversation_id, member_id?}` → `{name, group_name?, self, avatar, username?, phone?, conversation_id?}`: the profile of a member, or without
  `member_id` of the other person in a chat of two. `username` and `phone` only when the source gave them; `conversation_id` is the chat of two with
  them when there is one here. Clients open it from the member list, from a sender's name or picture in a group and from the title of a chat of two: large
  picture, name, `Username` and `Phone` with Copy on each, and Message where there is a `conversation_id`. A field that is missing has no row and no
  placeholder. `name` is the chat of two's title where there is one; `group_name` is what the group calls them when that differs. `avatar.path` often has no file ending:
  go by the content (JPEG, PNG, WebP), usually up to 256 px. (Next version: a library without the call answers `unavailable` or `unknown_command`, then members can't be tapped.)
- The same `person` for SZ Chat's own chats: `{conversation_id: "group:<group_id>", member_id}`, where `member_id` is the `conversation_id` of a member row (`you` for the person)
  or the `sender_conversation_id` of a message, and `{conversation_id}` for a private chat → `{name, group_name?, self, avatar, friends_id?, conversation_id?, requested?: true,
  blocked?: true}`. Message with `conversation_id`; else Add friend (`add_by_id`) with `friends_id`, unless `requested` or `blocked`. A guest who is no friend has no `friends_id`:
  a group does not tell its guests each other's.
- `resolve_card {conversation_id, item_id}` → `{}`: asks the app for the address of a shared card, see **Cards**. Again while it is asked for: `{}`, and the app is not asked twice. `stale`: there is nothing to ask for. `unavailable`: the app has none.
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

**Groups on every device.** A member takes part with all their devices: each lists the group, has its messages since that person joined, and shares one unread count.
A device connected later gets them too. Nothing is to be done in a client for this, and nothing is to be said about it.

- A group works this way once every device of everybody who joined takes it. Until then a group in which somebody has several devices answers as before: `state: "unavailable"`,
  now with `unavailable_reason: "group_needs_update"`, and `create_group` and `accept_group` answer the error `group_needs_update`. (Earlier libraries say
  `group_single_device`.) The text in the group: "Works again once everyone has updated SZ Chat." After a refused `create_group` or `accept_group`:
  "Someone in this group needs to update SZ Chat first."
- A name or picture its creator gave a group: `change_group {group_id, title?, picture?}`, with at least one of them; `picture` as in `set_picture`, or `{kind: "none"}`.
  Offer it only when the `welcome` lists `groups.change` and the group's `features` hold `rename` and `picture`: that is the creator, on any of their devices.
  Everybody else gets `not_allowed`.
- `avatar: {kind: "image", path}` on a group's row in the `groups` view and in `group_conversation`, when it has a picture; without one the field is missing.
- The question before joining another profile, when this one is in groups: its `confirm.body` says what happens to them. A client whose question has its own words adds `confirm.groups`, a text to show as it is.

**Muting a group**, capability `groups.mute`. `set_muted {conversation_id, muted}` with `conversation_id: "group:<group_id>"` → `{}`; `muted: true|false` is on every group's row in the
`groups` view and in `group_conversation`. It holds on all of the person's devices, and nobody else learns of it. A muted group posts no notification; `unread_count` goes on counting.
There is no feature for it: where the capability is, every group can be muted. `not_found` for a group that is not here.

**Muting reaches the host at once** (2026-12-25), capability `push.mutes.v1` (phones)

- `set_muted` tells the host in the same moment, instead of with the next round (every 8 seconds, at rest every 4 minutes). Apps change nothing for that. Applies to people, groups, linked chats and the feedback channel, muting and unmuting.
- `push_mutes` (no fields; same conditions as `push_register`) is answered `{"told": true}` as soon as the host knows every chat that is muted now, `{"told": false}` after 20 seconds without that. A phone app sends it right after `set_muted` and keeps running until the answer.
  After `false` nothing is lost: the library tells the host by itself once it is connected.
- `push_rest` answers `moving: true` while a mute is on its way.

**Muting until a time**, capability `chats.mute_until` (library 67)

- `set_muted {conversation_id, muted: true, until_ms}` mutes until then, in milliseconds since 1970; without `until_ms` for good. For people, groups, linked chats and the feedback channel. `invalid_field` with `until_ms` for a time that is over or no whole number.
- Beside every `muted` there is `muted_until_ms`: the time, or `null` for a chat that is not muted or muted for good.
- The library ends it by itself, also when the app was closed at that time: `muted` turns `false` and the view changes. The app sets no timer.
- What was said last holds: a new `set_muted` replaces the end, also with an earlier one.
- All of the person's devices have the same end. A device with an older library shows the chat as muted, without a time, and hears of the end from the others once one of them runs.
- A phone whose app is closed gets its visible pushes again from that time on, if the host knows ends; from an older host once one of the person's devices has run after the end.
- Offer times only where the capability is, or the chat would stay muted for good.

**Photos, files and voice messages in a group**, capability `groups.files`. `conversation_id` is `group:<group_id>`. The group's `features`, on its row and in `group_conversation`, say what this person can send now: `photo`, `file`, `voice`. Show the ordinary control for each that is there, nothing for one that is not.

- `send_files {conversation_id, files, client_token}` and `send_message {conversation_id, text, client_token, attachments}`, with `files` and `attachments` as everywhere (`path`, `display_name`, `preview`).
  With attachments, `text` is the caption of the first one; at most 4,096 bytes. Answers `{message_id, transfer_ids}` (`send_files`: `transfer_ids`). `send_group_message` stays, for text alone.
- Such a message in `messages` has `kind: "transfer"` and, besides what every message there has (`history_id`, `sender`, `outgoing`, `sent_at`, `state`, `reactions`, `actions`), the fields of a photo in a linked chat:
  `transfer_id`, `media: "photo"|"video"|"voice"|"file"`, `caption` (string or null), `duration_ms`, `file {name, size, path, …}`, `thumbnail {path, width, height}` (`path` `""` while no picture is here), `progress`, `transfer_state`, `transfer_label`.
  `state` still says how far the message is, as today; `transfer_state` says where the file is: `waiting_for_you`, `receiving`, `received`, `failed`, and `sent` for one's own.
  `text` holds the caption or `Photo`, `Video`, `Voice message`, or the file's name, for the row, the notification and for clients that don't know the kind.
- `accept_offer {transfer_id}` gets one that waits (action labelled "Download"), `cancel_transfer {transfer_id}` stops getting it, as the item's `actions` offer. Photos and voice messages up to 10 MB come by themselves.
  `transfer_id` is a word of its own (`group:…`): hand it back as it is.
- What it answers is `quote {sender, text, item_id}` beside the `caption`, as in a linked chat; `caption` is without the quote's lines, `text` has them as before.
- `recall_message`, `react`, `person` as for any message there. `edit_message` is not offered on a file. One's own file stops being sent by taking it back; `cancel_transfer` is only for one that is coming.
- `progress` is the object a linked chat's file has. There is no size limit of the group's own: a file that can go in a private chat can go here.
- `files_note`: a string to show quietly where one picks a photo or file, or missing. For example "Mia needs to update SZ Chat on all devices to see photos and files." Those people get the caption and a line that says so in place of the file.
  It can be there without the three features too: then it says why this group can't take files now. Show it where the control would be, or in the group's details.
- Several at once are an album as everywhere: `album {id, index, count}` on each of its messages, the caption on the first.

**Mentions in SZ Chat's own groups** (2026-12-25), capability `groups.mention`, feature `mention` on the group (there whenever the person can write). `conversation_id` is `group:<group_id>`, as for `react`.

- `mentions: [{conversation_id, name}]` on `send_group_message`, on `send_message` to a group (also with `attachments`: it is about the caption, on the first message), and on `edit_message`.
  `conversation_id` is that of the row in `members` or `group_members`; `name` is what stands after "@" in the text. Names are found as in linked chats: the longest one after "@", not in an e-mail address, not in a quoted line,
  not where a Latin name goes on with a letter. Whom the app names counts first; another "@Name" counts when exactly one member has that full name; of two with the same name, nobody. Somebody who is not in the group is passed over without an error.
  At most 7 people per message; the first 7 in the text count. The text itself is sent as written.
- `edit_message`: with `mentions`, those count from then on (`[]`: only those named in full). Without the field, whoever was mentioned stays so while their name is still there. An edit never posts a notification; the row shows it while the message is unread.
- `mentioned: true` on a message of somebody else's that means this person. `mentioned: true|false` on the group, in `groups` and `group_conversation`: an unread message means them. It goes when the group is read, on any of their devices.
- Such a message posts a notification although the group is muted, also when the app is closed. The notification itself is the ordinary one.
- `group_members` (and `members` on `group_conversation`) now has everybody who is in the group, for guests too, in groups with `distribution`. A guest who is no friend has `conversation_id: "member-…"`, the same as `sender_conversation_id` of what they write,
  `name` as above their messages ("Leo · 1a2b3c4d"), and **`alias`** ("Leo"): what they call themselves. Where `alias` is there, show and write that after "@". `person` works for them too. Rows with `left: true` or without `joined` are not to be offered, nor `self`.
  In a group without `distribution`, `members` on `group_conversation` has everybody, as before.
- Announce `groups.mention` together with `groups.files` and `groups.members`. The full list comes only to somebody all of whose devices announced all three once.

*Earlier apps.* They see the text and nothing else, and hold nobody back. Two people with this library can mention each other in a group whose creator has an earlier one. There, guests know the creator and whoever has written, as before,
and while the group is muted and the app closed, a mention that reaches the person through the mailbox does not ring: the notification comes when the app next runs.

**Adding and removing people, leaving a group**, capability `groups.members`; features `add`, `remove` (the creator), `leave`

- Groups without `distribution` (everybody is everybody's friend) have a fixed list: no `add`, `remove` or `leave`; `members_note` says so.
- `change_members {group_id, add?: [conversation_id], remove?: [conversation_id]}` → `{}`. `add`: friends, invited as when the group was made (they accept or decline). `remove`: the `conversation_id` of rows in `members`.
  Somebody added sees only what is written after they joined. Somebody removed gets nothing written afterwards. Both can be done while they, or others, are away.
  Somebody who is in, or invited, already is passed over. If one of them can't be added, nobody is. There is no limit to how many.
- `cannot_add: [conversation_id]` on `group_conversation`, for whoever has `add`: friends not to offer, because they are in, are invited, or need to update SZ Chat first.
  `cannot_add_note` is a sentence about them for the page where people are chosen, e.g. "Mia and Leo need to update SZ Chat before you can add them."; missing when there is nothing to say. When `change_members` adds nobody, its error's `message` names who couldn't be added.
- A row in `members`, and in the pages of `group_members`, has `can_remove: true` where that is offered, and `left: true` once they left or were removed: list those not at all. `member_count` leaves them out.
- `leave: {label, confirm {title, body, confirm_label, cancel_label, destructive}}` on `group_conversation`: show `label` as the menu entry and ask `confirm` as it is, then `leave_group {group_id}` → `{}`. For the creator it ends the group for everyone, and the words say so.
  A `remove` is asked with `remove_confirm` (the same fields) of that `members` row.
- Afterwards the group stays with its messages, `can_send: false`, `state: "unavailable"` and `unavailable_reason: "left" | "removed" | "ended"`. **`notice`** is then the text to show in place of the writing field ("You left this group."); show `notice` whenever it is there, also for a reason you don't know.
  It is on the row in `groups` too.
- Taking a group off the list: feature `delete` and `delete_history {conversation_id}`, capability `chats.delete`. It is there for every group except an open invitation; afterwards the row has `chat_deleted: true`. A group the person left, was removed from, or that ended goes for good; any other comes back with its next message.
- "Leo left", "You removed Leo", "Mei joined" are `messages` of `kind: "event"` with `label` and `text`, like a message that was taken back. Never unread, no notification.
  Their `history_id` starts with `e`. `mark_group_read` and `message_id` of `group_conversation` take it and mean the message before that line; `latest_history_id` never is one. Nothing there can be reacted to, quoted or deleted.
  A group the person left, was removed from, or that ended can still be marked as read.
- Errors: `group_needs_update` when somebody's app is too old for that (`members_note` on the group says so beforehand, and then `add` and `remove` are missing), `not_allowed`, `stale`. Each comes with a `message` to show as it is.

Between helpers these are group events too, in the field GROUP of a MESSAGE. None goes to a device that did not say it knows them (STATUS, inner field 15):

- `[2,"chain",id,list,part,of,bytes]`: a person's signed list of devices, for their friends, in parts of 12,000 bytes.
- `[2,"devices",group,0|1,time]`: the creator says whether the group works this way.
- `[kind,"title",group,time,title]` and `[kind,"picture",group,time,picture,part,of,bytes]`: from the creator; the newest time holds.
- A `post` or `change` written on another device than the one its author is known by has two more values after the signature: that device, and by whose word it is the author's
  (`[[device,signer,signature],…]`, at most 8). A post of a device that was removed is taken only if it was written before, and for seven days; an edit, a taking back or a reaction of it never.
- A refused group event is sent again later, less and less often: the other side may not have heard of a new device yet.

**What to ask first**: the action `recall_message` has `confirm {title, body, confirm_label, cancel_label, destructive}`. Show it as it is: a file's body says something
different from a message's.

**Events** have `label`, the same as `text`.

**Notifications of a message taken back**: `szchat.withdraw` with `keys` takes away only the notifications with those `key`s; `left` holds the requests that still stand in that
`thread`, for a client that shows one notification for the whole chat: draw it again from `left`, silently, and only if it is still showing. Without `keys` the whole thread goes, as before.

**Previews from a phone**: each entry of `files` and `attachments` may have `preview`, the absolute path of a baseline JPEG (not progressive) made by the app, at most
512 pixels a side and 512 KiB. The other side sees it before the file arrives. One that does not fit is left out; the file goes all the same.

**Words with a photo or file, and albums** (from a client that announces `chats.captions`; the `welcome` lists it too):

- One `send_message {conversation_id, text, client_token, attachments, quote_item_id?}`, `attachments` in the order shown. `text` goes with the first file when every device of both people shows such words and
  it has at most 4,096 bytes; otherwise as a message of its own, as before. The client needn't know which: `message_id` is "" when it went with the file.
- `caption` on a file's item, a string or null, in every state: waiting, declined, cancelled, failed. With `quote_item_id` the item has `quote` as a message has, and `caption` leaves the `> quote` form out.
- `album: {id, index, count}`, or null: photos and videos of one `send_message` or `send_files`, at most ten; the eleventh begins the next. `index` counts from 0, `count` is how many of it are in this chat here, so it
  changes while they arrive or when one is deleted or taken back. A file of another kind sent between the photos stands after the album. Null for a photo that stands alone, and for those of a friend with an older app. Each stays an item of its own.
- `media: "photo"|"video"|"voice"|"file"` on a file's item, by its name's ending.
- `sent_ms` on every item but the day lines: when it was sent, in milliseconds.
- The words are found by search and shown by the list, a quote and the notification, and a link in them is among the `links` of `conversation_media`. `edit_message` changes them (`edited: true`); a file sent without words takes none.
- Between helpers: STATUS, inner field 17 (4 bytes), bit 0, says that a device's app shows them; it is remembered, and told among the person's own devices. Only then an OFFER carries SENT_AT, TEXT, QUOTE and
  ALBUM (66): an ID of 16 bytes, the place and the number (1 byte each). The ID counts only together with the time the album was sent. An older helper leaves out all four.

**Photos, voice messages and videos by themselves** (from a client that announces `files.auto`; the `welcome` lists it too; without such a client every file waits as before):

- From friends whose key isn't in question, decided once, when the offer is new: photos and voice messages on mobile data, and videos too on Wi-Fi or a cable, each up to a size. All else waits with `accept_offer` and
  `decline_offer`. A Wi-Fi the system calls metered counts as mobile data; while roaming, or with data saver or low data mode on, nothing comes by itself.
- `settings` has `auto_files: {label, note, mobile: {label, mb, value_label, choices: [{mb, label}]}, wifi: {…}}`; `mb` 0 is "Never". `set_auto_files {mobile_mb?, wifi_mb?}` → `{}` with an `mb` of the choices, else `invalid_field`.
  For this device only. At first 10 on mobile data and 50 on Wi-Fi.
- `set_auto_accept` of a friend stands above it: on, everything of theirs is taken as before; switched off, photos wait too, on all of the person's devices. Never touched, the sizes count.
- `get: {label}` on a photo, video or voice message of a friend that waits, else null: draw its place with `file.size_label`, and one tap calls `accept_offer`. The label is for screen readers. `actions` still has both.
- They are published in the store's `received/friends`, not in Downloads; `file.path` names them. One taken with a tap from an app with `files.auto` lies there too and doesn't count in the day's limits. `fetch_from_friend` puts a photo, video or voice message there too. The meta line doesn't say "accepted automatically".
- Such a file doesn't make its row in the list `waiting`, and the notification says "{name} sent a photo", whether or not it is here yet.
- In 24 hours, for each friend: 200 files, 100 MB on mobile data, 1 GB on Wi-Fi; for all friends on mobile data 200 MB. Nothing comes by itself when less than 2 GB would stay free. What came once, or was deleted here, doesn't come by itself again.
- The phones' `route` object has `limited`: roaming, data saver or low data mode. It is never sent.

**Read, typing, last seen** (`chats.presence`, between friends; the app announces it when it has the question and the three switches):

- **The question comes first.** Nothing of the three is sent or shown until the person answered on one of their devices: not asked yet, on, or off.
  - The `list` view has `privacy_question: {text, allow, choose, not_now}`, else null (also while the person has no friend). Show it in the chat list with these texts, as a question with three buttons.
  - `allow`: `set_privacy {read: true, typing: true, last_seen: true}`.
  - `not_now`: `set_privacy` with all three false. Nothing goes and the question doesn't come back, on any of the person's devices; the switches stay in the settings, off.
  - `choose`: open the three switches, all off, and call `set_privacy` with all three when the person leaves that page. Until then nothing goes. Only what the person switches on is shared; leaving it untouched is the same as `not_now`.
  - Closing the app or going past it is no answer. Never answer it for the person, and never call `set_privacy` at the start.
- `set_privacy {read?, typing?, last_seen?}` → `{}`, true or false, for all of the person's devices. Any call is the answer; what it leaves out keeps its value, at first off. Other values: `invalid_field`.
- The `settings` view has `privacy: {asked, label, note, read: {on, label, note}, typing: {…}, last_seen: {…}}`. With `asked: false` all three are off; do as after `choose`.
- Each counts both ways: with one off, friends don't learn it and the person doesn't see it of anybody. "Read" counts from the moment it is switched on: what the person read before, or while it was off, is never told afterwards. A call that says "on" again changes nothing.
- **Read:** own messages and files have `read`; true once the friend read them, and then the label (`status.label`, `status_label`) is "Read". `status.state` stays `delivered`. In the `list` view `newest_state` can be `"read"`.
- **What counts as read** (`chats.seen`): the app says which message was on the screen, with `seen {conversation_id, item_id}` → `{}`. An app that announces `chats.seen` must do so, or friends never see "Read"; it does so only when the helper offers it too.
  - `item_id`: the newest message or file that was on the screen, the person's own or the friend's; of an album its newest photo. Only while the list is at rest, the window is in front, the app is unlocked and nothing covers the chat. An item that isn't in the chat: `not_found`.
  - Call it when that item changes, and again with the same item when a message comes into the visible part above it: a friend's message can cross with the person's own and be drawn above it. Not while scrolling.
  - The friend is told "Read" up to that message and no further. It counts for all of the person's devices. Opening the chat, a message that arrives in the open chat, and writing one tell the friend nothing.
  - `mark_read`, and an answer written in a notification, count as read up to the newest message.
  - The person's own number of unread messages stays as it was: opening the chat clears it.
  - In a group or a linked chat the answer is `{}` and nothing happens.
  - An app without `chats.seen` counts a chat as read when it is opened, as before. A device of the person with an older library still tells the friend "Read" for a chat that was opened on any of them, until it is updated too.
- **Typing:** `set_typing {conversation_id, what: "text"|"voice"|"none"}` → `{}` when it changes and again every 4 seconds while it goes on. It ends after 6 seconds without a call, and when a message is sent. In a chat where it has no use the answer is `{}` too.
- **Last seen:** on a computer the app calls `set_active {active}` → `{}` when its window comes to the front and when it no longer is. On a phone the library knows.
- The conversation view and the rows of the `list` view have `presence: {typing: "text"|"voice"|null, online, last_seen_ms, label, short}`, else null. `label`: "typing…", "recording a voice message…", "online", "last seen today at 14:02". `short`, where there is little room: "recording…", "last seen 14:02", "last seen yesterday", "last seen 23 Dec". Show it under the name; in the list only while `typing` isn't null, in place of the last message.
- **When it goes.** At once on a direct connection. Over the relay read and last seen go every 30 seconds whatever happened, always the same length, and typing never, so the relay learns nothing from it. It never makes a connection or wakes a phone: an app in the background is told when it comes to the front. How far somebody read also goes with their next message, inside its encryption, wherever that waits.
- A friend's older app: "Delivered" stays, `presence` is null. Groups have none of the three. Linked chats have only typing.

Wire: STATUS `shows` bit 1 (2): this device's app shows it; PRESENCE goes to nobody else, and to nobody while their key change waits. PING field 67 PRESENCE, 18 bytes: version 1; bits 1 read, 2 typing, 4 last seen (what the sender shares), 8 here now, 16 writing, 32 recording; read up to this SENT_AT (u64 ms, 0 unknown); last here (u64 ms, whole minutes, 0 unknown). MESSAGE field 68 READ_TO, u64 ms, only to a friend who shares read too. READ_SPAN, field 70, 16 bytes, on PING next to PRESENCE (always, 0 and 0 say nothing) and on MESSAGE in place of READ_TO: two SENT_AT (u64 ms), read after the first and up to the second. The first is not 0 when some of the friend's messages were read before "read" was switched on; then PRESENCE says 0 for "read up to", and an older app, which would take all before it as read, hears nothing. The times are the ones the writer gave the messages, also when their clock was ahead (up to an hour) and the message was kept with its time of arrival. The receiver leaves out what lies between the time it held and the first one. It keeps only later times, none more than an hour past now. One exception: when the friend's device that told it says an earlier time in PRESENCE, a message got there late and is unread, and the earlier time counts.

Own devices: an ITEM event has field 16, the time the sender gave a message, if that was ahead of its arrival.

Known: a message that got there late, from before "read" was switched on, can be shown as read although it was not on the screen. A message that lands above the visible part of an open chat too, unless the app calls `seen` again.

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
`send`, `photo`, `file`, `voice` (each can be sent), `quote`, `members`, `mention`, `react`, `recall`, `edit`, `format`, `hide`. Show the ordinary control for
a feature in the list, and nothing for one that is not. In SZ Chat's own private chats, `features` only ever holds `react`, `recall` and `edit`; its groups the same, while every member takes them.
`format`: offer Bold, Italic, Strikethrough and Code while writing, as in SZ Chat's own chats, which have it without the word; `text` then holds SZ Chat's signs, see **Text styles** below.
`hide`: `||words||` are covered until tapped. Only where a linked chat has `format` and not `hide` is `||` ordinary text, shown as typed in its messages, in the list, in quotes and in notifications. With neither, `||words||` are covered too: something older on the way may have left `hide` out.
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
  Files are under `received/` (own ones where they were, or `Outgoing/`), pictures and icons under `thumbnails/`, in the helper's home. New photos up to 10 MB come by themselves, also while their chat is closed (§ Photos in advance), voice messages never.
- `card` on a `message`: something shared, such as a link, see **Cards** below.
- Own messages may have the actions `recall_message` and `edit_message`, only while the connector allows them.

**Cards.** A `message` item with `card` is a link, article, mini app, place or contact that someone shared. Draw the card in its bubble in place of
`text`. `text` stays there for copying and for apps that know no cards.

| Field | Meaning |
|---|---|
| `kind` | `link`, `app`, `place`, `contact`, `record` (a saved piece of a chat) or `other`. Choose a symbol by it; treat any other word as `other` |
| `title` | Always there, up to 200 characters. `description` (up to 500) and `site` (the name of the site or mini app, up to 80) are strings or null |
| `caption` | What the person wrote with it, or an address that can't be the card's `url` (such as `http://…`), or null. Show it above the card, like the caption of a photo |
| `picture` | null, or `{path, width, height}`: a small JPEG, PNG or WebP. `path` is `""` while it is still coming: keep its place |
| `url`, `host` | The https address and the server it leads to, or null |
| `open` | null, or `{url, label, failed}`: a link into the app. `label` is "Open in <app>", or "Open <app>" when the link only starts the app and can't show this very thing; show `failed` when nothing on this device opens it |
| `state`, `note` | null, or `asking`, `failed`, `none` with a line to show at the bottom of the card |

What a tap on the card does: with `url` it opens that address in the browser. Else with `open` it does what the button `open.label` does. Else, with the action `resolve_card`
in the item's `actions`, it calls `resolve_card {conversation_id, item_id}` → `{}`; the answer comes as a change of the item. Else nothing: draw it as something that can't be pressed.
With both `url` and `open`, `open` is a second button. Message menu: Copy link where there is a `url`.

Everything in a card was written by the source, which may be wrong or hostile. So every client keeps to this:

- Nothing opens without a tap, and nothing opens late: when the address comes after `resolve_card`, the card changes and the person taps again.
- Nothing is loaded from `url`: no preview, no site icon, no look-up, no DNS query ahead of the tap. That would tell the site who reads the chat, and when. `picture` is all there is.
- Show `host` on every card that has a `url`, apart from `site` and `title`, in letters that the source can't imitate. If it is too long, cut its beginning, never its end.
- Open `url` in the ordinary browser, never in a web view of the app. Open exactly the string given, and only `url` and `open.url`; never an address found in `title`, `site` or `description`.
- `open.url` goes to the system as a plain address: `openURL` on Apple systems; on Android `ACTION_VIEW` with `Uri.parse` and `CATEGORY_BROWSABLE`, never `Intent.parseUri`, no
  extras, no permissions granted, and never to SZ Chat itself. The first time for each linked app, ask with the name of the program that the system found for it, where the system does not
  ask by itself (Mac, Android).
- `picture` is decoded like any picture from someone else: at the size it is shown.

**Notifications** have `thread` and `conversation_id` = the ref, the chat's name as title and, in a group, "sender: text"; there also `sender_id` (library 66), the `id` in `conversation_members` of who wrote the newest message, absent while previews are off. Read state is shared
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

`unread` of a `plugin_apps` row is the number for the app's tab: its unread messages without those in chats that are quiet now (`muted` on
their rows: muted themselves or by their folders). `plugins_revision` rises when muting changes it. Whoever adds a folder's other chats
to it leaves the muted ones out too. The rows of the chats go on counting all of theirs.

## Connector: what may travel

All in `SZP2 {json}` as above, a whole message up to 32 KiB. New **fields** may go to every app. New **kinds** go only where `plugin_requests`
answers `level: 2`, because an older app would show them as text. Pictures in a frame are base64 JPEG, PNG or WebP. Member, media and
picture ids: `media.id` and `picture` are 32 lowercase hex, member ids `[A-Za-z0-9._-]{1,128}`.

Source → app, fields:

| Field | On | Meaning |
|---|---|---|
| `features: [string]` | thread | What the person can do there: `photo`, `file`, `voice`, `quote`, `mention`, `react`, `recall`, `edit`, `read`, `sticker`, `format`, `hide`. `can_reply` decides text. Absent: text only |
| `picture` | thread | The chat's picture. Another picture has another id |
| `member_count` | thread | |
| `person {username?, phone?}` | thread | In a chat of two: the other person's. Same limits as for a member |
| `sender_id` | event | The member who wrote it |
| `media {id, name, size, kind, mime?, width?, height?, duration_ms?, preview?, has_preview?, caption?}` | event | `kind`: `photo`, `video`, `voice`, `file`. `preview` up to 12 KiB before base64, never on `history`: `has_preview: true` there. `caption: false` when `text` is only the `Photo` or file name that older apps need |
| `media.sticker: true` | event | With `kind: photo`: a sticker or an animated picture. Apps that know it draw it without a bubble, small (about 160 dp), and play GIF or animated WebP; the others show it as a photo. The item has `sticker: true`, `media: "photo"`; its original (`file.path`, unchanged) is fetched by itself when it comes on screen up to 2 MB, else with Download as any photo. Clients keep it out of the photo gallery: it is not among the pictures one leafs through from a photo, nor in a chat's list of photos. The source gives `name` the ending of its format (`.gif`, `.webp`, `.png`, `.jpg`): `file.path` keeps it, and clients choose by it whether it moves. List, notification and spoken text say Sticker. `text` stays `Sticker` with `caption: false` |
| `media.sticker: true` | reply | Only on a thread with `sticker` among its `features`. With `kind: photo`, and `text` is `Sticker`: one of the person's own stickers, a WebP, GIF, PNG or JPEG up to 2 MB, maybe moving. Send it as a sticker, in another format if the app needs one. Without the feature the same picture comes as a photo |
| `card {kind, title, description?, site?, url?, open?, id?, preview?, has_preview?, resolve?, caption?}` | event | Something shared, see **Cards on the wire**. With a picture, `media` (a `photo`, never a sticker) stands beside it |
| `coming {kind, state?, width?, height?, caption?}` | event without `media` and `card` | A picture that isn't here yet. `kind`: `photo`, `video` or `sticker`; `state`: `waiting` (default) or `failed`. `text` is the word with `caption: false`, or what the person wrote with it. An `update` with `media` ends it, one with neither keeps it, `coming: null` ends it without a picture |
| `partial: true` | event | `text` is only the beginning. An `update` with the whole text and without `partial` completes it |
| `media.on_tap: true` | event | Getting the original does something over there, so it is fetched only when a person asks. `size` is then more than 10,000,000 for libraries that don't know it: they fetch photos up to that by themselves, and before library 61 voice messages too |
| `media.too_big: true` | event | The source will never have the original: no download is offered |
| `quote {event_id?, sender?, text?}` | event | `text` up to 240 characters. Left out for a message that disappears: it is looked up while that is still here |
| `expires {after_s, at_ms?}` | event, reply | It disappears `after_s` seconds (up to a year) after it was read. `at_ms`: its end, once that is known. The earliest end counts; an `update` never moves it back. A reply has no `at_ms`: it runs from the `result` `sent` or `submitted`. Only to devices whose `hello` has `expires` in `can` |
| `expires_s` | thread | What a message written there carries as `after_s`. Absent: it stays |
| `mentions: [{id, name}]`, `mentions_me: true` | event | `text` holds `@name` |
| `translation {language, text}` | event | The translation the app itself already has. The event's `text` is always the original. `language`: what it is translated into, `en`, `zh-Hans`; `text`: only the words of this message, up to 16,000 characters. It may come later, as an `update` with the same `text`: no notification, nothing unread, no `edited`. An `update` with the same `text` and without it keeps it, one with other words ends it; the bridge sends what counts now each time. Never with a `text` of more than 3000 characters, which goes on in other messages, nor in a `quote`. A library that doesn't know the field ignores it. If the whole message would be over 32 KiB, `preview`, `mentions` and the words of the quote go first, then this |
| `notice: true` | event | About the chat, not by a person: "Mei added Leo". Never unread |
| `edited: true` | event with `update` and `rev` | A person changed it |
| `recalled: true` | event with `update` and `rev` | A person took it back. `text` says so for older apps, which then lose the old text too. With `history: true` it was taken back before the import |
| `removed: true` | event with `recalled` | The source corrects its own mistake, a message stored twice for instance. The message goes from every device without a trace, a notification or an unread mark, and nothing brings it back. Apps that don't know the field show it as taken back. Only for the source's own events; a person's reply sent from the app stays |

Source → app, kinds:

- `read {source, thread_id, event_id, rev, timestamp_ms}`: the person read this chat in the app itself, up to and with this message. The highest `rev` counts. It never makes anything unread and is
  shown nowhere. A message that isn't here yet is waited for. Only to devices whose `hello` has `read` in `can`.
- `members {source, thread_id, event_id, timestamp_ms, members: [{id, name, picture?, me?, left?, username?, phone?, chat?}]}`, up to 100: changes per
  member, newest `timestamp_ms` wins. `username` up to 64 characters and `phone` up to 32, as the person themself could show or dial them; `chat` is the `thread_id` of
  the chat of two with them.
- `thread` also: `reaction_choices`, a list of up to 100 emoji of up to 32 characters each in the order to show them, or `"any"`: what one may react with there. Missing: the usual six. Only with the feature `react`.
- `thread` also, in a chat of two: `person.details: [{label, value}]`, at most 12 lines about the other person, label up to 40 characters, value up to 500, plain text. A new `person` replaces the old lines.
- Feature `contact` on a `thread`, and from the app `action: "contact"` with only `thread_id`: the person opened the page of whom they talk to there. It comes at most every ten minutes for a chat. The source
  may then publish the chat again, with a better picture or more `details`. No answer is waited for. **It goes only to the person's own computer that runs the source.** The source must not do anything with it that
  the other one could notice, such as a visit to their profile that the app over there tells them about; if it can't look without that, it doesn't offer the feature.
- Feature `typing` on a `thread`: the app can show that somebody writes here, so it is told. What it shows of others comes without the feature, see Notes of the moment.
- Feature `format` on a `thread`: the app has bold, italic, struck through and code. Feature `hide`: it has hidden words. See **Text styles**.
- Feature `load` on a `thread`, and from the app `action: "load"` with `event_id`: somebody wants that picture or the rest of that text now. Results: `sent` once the update is published, `failed`: they may try
  again, `gone`: nothing is offered any more.
- `reactions {source, thread_id, event_id, rev, reactions: [{emoji, count, by?: [{id, name}], me?}]}`: all of that message's reactions, highest `rev` wins.
- `app {source, app_name, event_id, icon, scheme?, timestamp_ms}`: the app's icon, up to 16 KiB before base64. `scheme`: how links into the app begin, without the colon. The newest record counts.
- `app {source, app_name, event_id, timestamp_ms, alert?, needs_you: {id, rev, title, text, text_desktop?, open?, thread_id?, since_ms, reminder?}}`, or `needs_you: {id, rev, done: true}`: the app
  needs the person. One at a time for a source; the highest `rev` wins, whatever comes last. It is an `app` record, so apps that know nothing of it take it silently. `open`: a scheme and `://`,
  by the rules for `scheme`; not together with `thread_id`. `alert: true` on a new one and on each reminder wakes a sleeping phone. `hello` with `level: 3`: a device of the person shows it, so
  what is said in a message for older ones isn't needed there. The tap comes back as `action` `resolve` with an empty `thread_id` and the id as `event_id`.
- `request {source, app_name, event_id, name, picture?, text, state: "waiting"|"accepted"|"declined"|"expired", can_decline?, thread_id?, rev, timestamp_ms}`: someone
  asks to become a contact. `event_id` is the request's stable id; highest `rev` wins; `text` is their greeting, up to 500 characters; `thread_id` once
  accepted. Requests from before the import: send only those still waiting.
- `media`: the answer to a `fetch`. Only the library writes it.

App → source: `reply` as today with `media`, `quote {event_id}`, `mentions`; `action`; `hello {source, level, can, timestamp_ms}`, where `can` lists what this library takes beyond its level: `expires`, `read`. The person's devices give each other all they get, so a device lists only what each of them takes, and sends `hello` again when that changes. They know it of each other from `shows` in STATUS (bit 3, always set). To a device of the person that hasn't said it within 10 s, a message with `expires` goes as one that is gone already. The library writes and
reads them, the source sees them as rows.

**Text styles** (feature `format` on a `thread`). `text` stays plain text with the signs that SZ Chat's apps read everywhere: `**bold**`, `__italic__`, `~~struck~~`, `` `code` `` and ```` ```code over several lines``` ````.
- App → source: with the feature a person can style words in a message, in a change (`edit`) and in the words with a file. The source turns the signs into the app's own form, however that looks: `*bold*`, or a list of places. It reads them
  as SZ Chat's apps do, so that the others see what the person saw: `snake__case__name` and `2 ** 3` have no style. A style that the app can't show at that place goes and its words stay. SZ Chat's signs never reach the other side as signs.
- Source → app: the styles of a message come as the same signs, with spaces outside them, one inside the other and never across, and only where SZ Chat reads them. A style without a sign here, such as underlined, goes and its words stay.
  Signs that somebody over there typed stay as they are: there is none to say that they mean nothing.
- `quote.text`, names, titles, `notice` lines and what stands on a `card` have no signs of styles: they are shown in one line.
- Without the feature nothing is offered, and `text` goes both ways as it was typed; styles from over there come as words only.
- **Hidden words**, feature `hide`, which doesn't depend on `format`: this app has hidden words of its own. In such a chat `||words||` are covered until tapped, coming in and going out, and the source turns them into the app's own hidden
  words and back. The source names it in every chat of such an app, also where one can't write. Where a chat has `format` and not `hide`, `||` is ordinary text: it is shown as typed in every message, in the chat list, in quotes and in notifications, the person's own included, so that nobody believes something was hidden.
  A source whose app has hidden words always sends them with `||`, also in a quote, and turns `||` into them on the way out, whether the bridge knows `hide` or not.
  **Neither of the two means that nobody said**, not that there are no hidden words: `||words||` are covered then, as in every other chat. An older bridge or library leaves out both words, and what is hidden must not become open by that. So whatever knows one of them must
  know the other, and a source that names `format` for an app with hidden words must name `hide` with it.
- The bridge cuts a text of more than 3000 characters into several. A style or hidden words that go on in the next one end in the one and begin again in the other.
- The source names each only if it finds the word in `connector.FEATURES`: an older bridge refuses the whole `thread` with a word it doesn't know. A library that doesn't know it leaves it out, and the apps offer nothing.
- For connectors in Python `signs.py` (sz-connectors, `common/receiver`) does both ways.

**Cards on the wire**

- `kind` as in the view, `title` up to 200 characters, `description` up to 500, `site` up to 80. `text` stays required: the title (or what the source gives as `older`) and, on a line of its own, the address.
  `caption: false` says that `text` is only that; without it `text` is what the person wrote, and is shown with the card. `caption` as a string (up to 2,048) is shown in place of `text`: the
  library's `http://` address, say.
- The app's name for the kind ("Mini app", "Channels video") goes into `site` when there is no name of a site.
- The picture stands in `media` of the same event, a `photo`: libraries that know cards take it as the card's picture and show no photo, the others show the photo with `text`. So one event fits all of
  a person's devices. The original is answered by the bridge from the picture it keeps; the source is not asked.
- A card of kind `app` is written `"kind": "app"`, with the space: libraries up to December 2026 take the text `"kind":"app"` anywhere in an event for the silent record of an app, and would not notify.
- Words of a person that hold a line break and `SZP2 {` are sent with one more space before the `{`: the same libraries take the first such line for the event's own.
- `id`, `preview` and `has_preview` in the card itself, without `media`, work too. They are those of `media`: up to 12 KiB before base64, never on `history`. Another picture has another `id`. At most 1,024 pixels a side, or it is not shown.
- `url`: `https://` in lower case, up to 2,048 ASCII characters without spaces and ``"<>\^`{|}``. The server has a name with a dot, no user or password, and is no IP address and nothing
  ending in `.local`, `.localhost`, `.lan`, `.home`, `.internal` or `.arpa`.
- `open`: the same letters and length, and it begins with the `scheme` of the `app` record. It is shown only while the two agree, and never with `#Intent;` in it. Nothing but slashes after the colon (`demoapp://`): it only starts the app.
  A card with `open` is not asked for an address, so leave `open` out with `resolve`.
- `scheme`: 2 to 32 of `a-z 0-9 + . -`, beginning with a letter. One for each app. Refused: `about addressbook afp aim applescript bitcoin blob callto calshow cid content data dav davs dict ed2k ethereum facetime feed file filesystem ftp ftps geo git help http https im intent itms jar javascript ldap ldaps lightning magnet mailto maps market message mms mmsto nfs openvpn otpauth package prefs rdp resource rtsp shortcuts sip sips smb sms smsto ssh svn szchat szfriends tel telnet telprompt upi vbscript view-source vnc webcal wifi wireguard workflow ws wss xmpp ymsgr`; and all that begin with `android app- chrome com.apple edge facetime- itms- macappstore moz- ms- otpauth- safari- x-`.
- `resolve: true`: there is no address, but the app can look for it. The person's wish comes as the action `resolve`. Publish the message again with `update`, `rev` and the card
  with `url` or `open`, then finish with `sent`; or finish with `gone`: not available. `failed`: they may try again. Without an answer for two minutes the app says that it failed and may be tried again; until then a second tap asks nothing.
- An `update` can add a card to a message, or an address or a picture to a card. What the new card leaves out stays, but for `caption` and `resolve`. A photo sent before becomes the picture of a card without one. As with every `update` there is no notification and nothing becomes unread.
- What the library does not accept in a card is left out of it; a card without a usable title is no card, and `text` is shown.

Previews and pictures are asked for only when they come on screen, originals when someone wants them, except new photos. So importing old messages sends text only.

**Photos in advance**

The library sends `fetch` with `part: "original"` for a new photo as soon as its event is here, whether or not anyone opened the chat. For the source this is an ordinary `fetch`: it answers from the file it named with `ref`, and needs no other change.

- Only `media.kind: "photo"`, stickers included, with a known `size` up to 10,000,000. Never with `on_tap` or `too_big`, never on `history` or the person's own messages, and not the picture of a card.
- Never in advance: voice messages, videos, files, and the actions `read`, `contact`, `load` and `resolve`. A photo that came in advance sends no `read`: that goes out when the person opens the chat.
- At most 4 are open at once, over all of the person's devices together: each device takes its share of the 4 by its place in the list of their devices. One without an answer for 10 minutes gives its place to the next. What one device asked for is copied to the others from there. Only when that takes more than half a minute, they send a `fetch` of their own.
- Not in muted chats, not when older than a day, and each photo once: one that failed or was deleted to make room waits for a tap, one that was stopped for its chat to be opened.
- The sizes the person chose for photos on mobile data and on Wi-Fi count here and in the open chat, and nothing comes by itself while roaming or in data saver. A phone that does not know its network yet waits until it does. In advance the limits for a day count too, with the linked app as one friend. This holds once an app with `files.auto` has introduced itself; without one, photos come only while the chat is open, as before.
- A source for which getting a photo does something over there, or is slow or limited, says so with `on_tap`.

**Library calls for the source's profile**

- `plugin_requests {peer_id, source}` → `{level, replies: [...]}`. `level` absent or 1: an app without this chapter. Rows without new fields are exactly as
  before. Every row has `source`, `reply_id`, `thread_id`, `event_id`, `text`, `timestamp_ms`, and is listed until its result was sent:
  - no `action`: a message, with `media {kind, name, mime, size, duration_ms?, path}`, `quote {event_id}`, `mentions`. With `media`, `text` is the caption
    and may be empty; the row appears once the file is complete at `path`.
  - `action: "react"` with `emoji`, `on`; `"recall"`; `"edit"` with `text`; `"read"`: they mean the message `event_id`, or `target_reply_id` for one sent from
    here whose event the app does not know yet.
    `read` comes when the person opens the chat, once for each opening and also when nothing was unread, from the device it was opened on, and when they mark it read. With feature `read` only.
  - `action: "accept"` or `"decline"`: `event_id` is the request, `thread_id` is `requests`. Result `sent` or `failed`, and the `request` again with its new state.
    `submitted`: done, but the outcome could not be seen. The person is told to check in the app before trying again; a later `request` with its state clears that.
  - `action: "resolve"`: the address of the card of message `event_id` is wanted.
  - `action: "fetch"` with `media_id`, `part: "original"|"preview"`. For a picture `part` is `original` and `event_id` is empty.
- Up to 256 rows. Results as before, with the row's `event_id`, which may be empty: they are matched by `reply_id`. An edited or recalled own message changes
  in the app with its next event (`from_me`, `reply_id`, `update`, `edited` or `recalled`). `media.size` 0 means unknown. `gone` for a fetch whose file no longer exists. A `read` or `fetch` that is done needs no other result than `sent`.
- `plugin_media_done {peer_id, reply_id}`: the source has copied the file at `path`; it is deleted.
- `plugin_media_send {peer_id, source, media_id, part, reply_id, path}` → `{}`: answers a fetch with a local file. Resumable; the same `reply_id` never sends twice.
  It is also the fetch's result. `plugin_media_state {peer_id, reply_id}` → `{state: "sending"|"done"|"failed"}`: keep the file while `sending`.
- `plugin_send {peer_id, items: [{text, client_token, forget?}]}` (up to 64) → `{accepted}`: like that many `send_message`, in one step. `forget: true`: once the device has it, its words
  leave this profile and its file; that it was sent stays known, so the same `client_token` is never sent again. While no device has it, it stays.

An answer waits up to 24 hours for its source. The Python calls are described in `README.md`.
