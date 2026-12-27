# Shenzhen Friends client protocol, version 1.0

The contract between the Friends helper and every app that shows Friends: ShenzhenPDF's AppKit views and Shenzhen
Files' GTK4 views. It is complete enough that the helper, the C client library, the AppKit views and the GTK views
can be built without talking to one another. When code and this document disagree, one of
them is a bug; decide which and fix it in the same change.

- [Principles](#principles)
- [Transport](#transport)
- [Framing](#framing)
- [Lifecycle](#lifecycle)
- [Handshake](#handshake)
- [Capabilities](#capabilities)
- [Intents](#intents)
- [Replies and errors](#replies-and-errors)
- [Snapshots](#snapshots)
- [Views](#views)
- [Shared objects](#shared-objects)
- [Mentions](#mentions)
- [Thumbnails](#thumbnails)
- [Links](#links)
- [Devices](#devices)
- [Notifications](#notifications)
- [Fast transfers](#fast-transfers)
- [Friends protocol 1 and 2](#friends-protocol-1-and-2)
- [Static strings](#static-strings)
- [Limits](#limits)
- [Schemas](#schemas)
- [Changing this protocol](#changing-this-protocol)

## Principles

- **The helper decides; views render.** Snapshots are display-ready: rows already sorted, labels such as
  "Yesterday" or "Over Bluetooth, about 6 min", countdown text, badge counts and which buttons show. A view
  never sorts, counts, formats a time or a size, or decides whether a button appears. The only formatting a
  view does is filling the placeholders § Static strings names: `{name}` and `{count}` in the four drag strings,
  `{host}` and `{shown}` in the link warning, `{count}` in the new-messages pill.
- **Every user-facing string comes from the helper's catalog**, written for the person reading it, about what happens to
  their message: "Sends when Mei is nearby with ShenzhenPDF, Shenzhen Files or Shenzhen 3D open", never "Queued (no
  route)". Three exceptions exist because no helper is there to supply them: the client library's connection-state
  lines, the host adapter's Settings checkbox and disclosure (shown while Friends is off), and the `#` picker's row
  when nothing matches what was typed after the `#`, which names what that host offers ("No matching documents").
- **Strings are plain text.** Names, messages and file names come from other people. Views never interpret any
  string as markup (Pango markup, HTML, attributed-string formats). The only formatting is the rich-text
  segment array (§ Shared objects). Text may contain line breaks; render them as line breaks. One exception: a
  message's `text` marked `text_format` `markdown` is the Markdown its sender typed, and the host renders it with
  its own Markdown renderer at chat scale, or shows it as plain text when it has none (§ Views, `conversation`).
- **Unknown is ignored, never fatal.** Receivers ignore unknown fields, unknown event types and unknown action
  names (a view hides an action it does not know). The helper answers an unknown intent with `unknown_intent`.
- **Intents never queue in the client.** An intent sent while disconnected fails at once with `not_ready`; the
  helper owns every queue, so nothing is sent later behind the person's back. An intent still waiting for its
  reply when the connection drops gets `connection_lost` from the client library (§ Replies and errors).

## Transport

**State directory.** All Friends state for a Mac user lives in one directory shared by every app that hosts
Friends: `~/Library/Application Support/Shenzhen Friends/`, or `$SZFRIENDS_STATE_DIR` when that is set to an
absolute path (tests, probes, the two-helper harness). Builds signed with a team ignore the variable, the helper and
the apps alike (ADR 0002, Review amendments). The helper creates the directory with mode 0700.

**Canonical form.** Helper and clients canonicalize the state directory the same way before deriving anything
from it: resolve the deepest existing ancestor with `realpath()` and append the components that do not exist
yet. A client that starts before the helper has created the directory still agrees with it (`/var` is a symlink
to `/private/var`, `/tmp` to `/private/tmp`).

**Socket.** One Unix stream socket, in a directory with mode 0700 owned by the user:

| Form | Path | When |
|---|---|---|
| Primary | `<canonical state dir>/ipc/helper.sock` | the path is at most 103 bytes |
| Fallback | `<user temp dir>/szfriends-<16 hex>/helper.sock` | the primary path is longer |

`sockaddr_un.sun_path` holds 104 bytes on macOS including the terminating NUL, so a path longer than 103 bytes
cannot be bound or connected. Deep `SZFRIENDS_STATE_DIR` paths in tests exceed it; the fallback keeps them short.

- `<user temp dir>` is `confstr(_CS_DARWIN_USER_TEMP_DIR)` on macOS, used exactly as returned (it is per-user
  and already 0700). On Linux it is `$XDG_RUNTIME_DIR`, or `/tmp` when unset.
- `<16 hex>` is the 64-bit FNV-1a hash of the canonical state directory's bytes (no terminating NUL), lowercase,
  zero-padded. FNV-1a 64: offset basis `0xcbf29ce484222325`, prime `0x100000001b3`, XOR then multiply per byte.
  The hash only names a directory; it is not a security boundary.
- Test vectors: `""` → `cbf29ce484222325`; `"a"` → `af63dc4c8601ec8c`;
  `"/Users/tester/Library/Application Support/Shenzhen Friends"` → `b481e2f85812919d`.
- `szfriends_socket_path()` in `client/szfriends_client.h` computes both forms; the helper calls the same
  function, so the two can never disagree.

**Directory safety.** Before binding, the helper creates the socket directory 0700 and refuses (logs, exits) if
it is a symlink, is owned by another uid, or grants any group or world permission. The client applies the same
check before connecting and reports `SZFRIENDS_ERR_UNSAFE_DIRECTORY` instead of connecting. Both sides call
`szfriends_socket_directory_check()` from the client library, so the rule exists once.

**Peer checks, both ways.** On accept the helper reads the peer's uid with `getpeereid()` (`SO_PEERCRED` on
Linux) and closes the connection without a word unless it equals its own; signed builds also check the peer's
code signature through its audit token, without network access, off the helper's queue: a check still running
after 1 second refuses only that connection, and two such checks in a row make the helper step aside (§ Lifecycle). On connect the client checks the helper's uid the same way and refuses
another user's helper (`SZFRIENDS_ERR_PEER_UID`). A team-signed app also reads the helper's audit token
(`LOCAL_PEERTOKEN`) and sends nothing to a helper its team did not sign (`SZFRIENDS_ERR_PEER_SIGNATURE`): the app
supplies its Team ID and a code-signature check through `szfriends_set_signing_policy()`, and the library applies
the requirement the helper applies to its clients.

**Single instance.** The helper takes an exclusive non-blocking `flock` on `<state dir>/helper.lock` before it
binds. A second helper fails to take it and exits with status 0. Only the lock holder may remove a stale socket
file before binding. The holder writes `<pid> <build number>` and a line feed into the lock file (helpers before
26110402 leave it empty), which tells an app the build of a helper whose bundle is gone (§ Lifecycle).

**Other systems.** The same framing, handshake and frames run everywhere; only the state directory and the way
in differ (ADR 0015 § 3, § 8). Phones run the core inside the app and carry the frames over an in-memory channel.

| System | State directory | Way in |
|---|---|---|
| macOS | `~/Library/Application Support/Shenzhen Friends/` | the Unix socket above |
| Linux | `$XDG_DATA_HOME/shenzhen-friends` (or `~/.local/share/…`) | the Unix socket above (`SO_PEERCRED`) |
| Windows | `%LOCALAPPDATA%\Shenzhen Friends` | a named pipe, below |

On Windows the single instance is a byte lock (`LockFileEx`) on `<state dir>\ipc\helper.lock`, whose holder
writes its process id at the start of the file. The holder creates the pipe
`\\.\pipe\szfriends-<user SID>-<16 hex of the state dir>-<32 random hex>` with `FILE_FLAG_FIRST_PIPE_INSTANCE`,
`PIPE_REJECT_REMOTE_CLIENTS`, a DACL granting only the user and the user as owner, and writes its name to
`<state dir>\ipc\helper.pipe`. A client accepts that name only in exactly this form for its own SID and state
directory, connects with `SECURITY_IDENTIFICATION`, and before sending a byte checks that the server process is the
lock's holder, runs as the same user and at least the client's integrity level, is not an AppContainer, and owns
the pipe; the helper checks each client the same way. A name left behind by a helper that has gone is refused, and
the client then starts its own helper. `szfriends-contract::pipe` and `szfriends-helper-sys` hold the rules.

## Framing

- Each frame is one JSON object (RFC 8259, UTF-8) followed by one line feed (`0x0A`). Encoders never
  pretty-print, so a frame never contains a raw line feed; line feeds inside strings are escaped as `\n`.
- A frame is at most **8,388,608 bytes** (8 MiB), not counting the line feed. A receiver stops buffering as soon
  as a pending line exceeds the cap. The helper then sends `goodbye` with reason `protocol_error` and code
  `frame_too_large` and closes; the client library closes and reconnects. Senders never produce such a frame:
  the library refuses to send it (`SZFRIENDS_ERR_FRAME_TOO_LARGE`).
- Empty lines are skipped. Whitespace around the object, including a carriage return, is tolerated.
- Every frame has a string `type`. Client frames: `hello` and the intents. Helper frames: `welcome`, `reply`,
  `snapshot`, `goodbye`.
- Every client frame has an `id`: 1 to 32 printable ASCII characters, unique on the connection while its reply
  is outstanding. The library uses a decimal counter.
- A line that is not a JSON object, or a client frame without a usable `type` or `id`, is a protocol error: the
  helper sends `goodbye` (`protocol_error`, code `bad_frame`) and closes. A well-formed frame with a bad field is
  not; it gets a `reply` with `invalid_field` and the connection stays open.
- Opaque ids issued by the helper (conversation, item, transfer, subscription, nearby, scope ids) are 1 to 64
  characters from `[A-Za-z0-9_-]`. Clients never parse or construct them.
- Times that are not labels are RFC 3339 UTC strings ending in `Z` (`2026-10-12T06:51:10Z`). File sizes are
  JSON integers below 2^53.

## Lifecycle

- **Spawn.** While Friends is enabled in an app, the app calls `szfriends_spawn_helper()` once from a background
  queue at launch, never waiting for it: it tries the socket and spawns the embedded helper only when nothing
  answers (ADR 0002's connect-or-spawn). ShenzhenPDF instead waits for its first frame and, as it attaches, calls
  `szfriends_replace_refused_helper()`, which spawns only in place of a listener the signing policy refuses and
  otherwise leaves the spawn to the connection. The app then connects from its main loop. If that connection fails
  because nothing listens, the client library spawns (again) and retries with jittered backoff (first retry 50 ms,
  doubling, capped at 2 s). Any number of windows and apps may spawn at once; the lock makes it safe.
- **Prompts.** Starting Nearby can show the Local Network and Bluetooth permission prompts, which must never
  appear at launch for someone who has not opened Friends. The helper starts Nearby only after a client sends
  `activate`, which views send whenever the person opens the dropdown. Once the store records that permission
  was requested, the helper starts Nearby at launch too, which no longer prompts. Bluetooth also starts at launch
  when macOS already reports it allowed, which can be read without prompting (ADR 0004).
- **Exit.** The helper exits 10 seconds after its last client disconnects, so tab detach and multi-window
  restore (one process per window) do not bounce it, and 30 seconds after it started if no client ever connected
  (the app that spawned it died first). A client that sends `disable` and is the last client with Friends on
  makes the helper persist pending work and exit at once. The helper never outlives its apps.
- **Handover.** Each app embeds its own helper; the first app to start runs its copy, and an app whose helper is the
  same build uses the running one. A newer app that finds an older helper running asks it to step aside (§ Handshake,
  `embedded_helper`): the old helper stops accepting
  clients, waits until no chunk is in flight and no store transaction is open (at most 5 seconds; running
  transfers pause and resume from the verified byte count), sends `goodbye` with reason `handover` and its
  successor's version to every client, releases the lock and exits.
  - A client whose embedded helper's build number is at least the successor's spawns its helper immediately.
  - Any other client waits up to 10 seconds for the successor to appear, then spawns its own, so Friends keeps
    working if the newer app quit meanwhile. The newest helper wins whenever its app is running, so this
    converges.
- **Stepping aside.** A helper whose own executable was deleted, or whose starting path now holds another file (an
  update or an install replaced its app), checks every 2 seconds and then goes the way of a handover without a
  successor: it stops accepting, waits for work in flight (at most 5 seconds), sends `goodbye` with reason
  `shutdown`, and exits; the apps then start their own helper. It also exits cleanly on SIGTERM, which ShenzhenPDF's
  updater sends it before replacing the app that embeds it.
- **A helper that does not work.** A helper that takes the connection but does not answer `hello` within 6 seconds,
  or that closes it unanswered (or that the client refuses) twice in a row, holds the socket without serving. The
  client library asks it to leave (SIGTERM, then SIGKILL 2 seconds later) and spawns its own, but only when it is a
  Friends helper of the same user and never this process, and never when it runs from an installed app
  (`/Applications`, `~/Applications`) while the client's app does not, so a test copy or a build cannot end the
  person's Friends. One that refuses the client is ended only by an installed app and only when it does not run from
  one, so two installed apps never take turns ending each other's helper. Either kind is also ended, wherever it
  runs from, when its executable was deleted or replaced on disk, unless `helper.lock` records a build newer than the
  client's own (that one steps aside by itself): no app carries it any more, and a team-signed app cannot check its
  signature. The AppKit views show a spinner while
  Friends starts and, past 15 seconds without it, "Friends couldn’t start." with Try Again, which connects (and
  spawns) at once.
- **Reconnect.** After any disconnect the client library reconnects by itself and reports `READY` again.
  Subscriptions never survive a reconnect: subscription ids from the previous connection are void, and the host
  (the Objective-C link does this for the AppKit views) subscribes again.

## Handshake

The first client frame must be `hello`; any other frame first is answered with a `reply` error
`hello_required`, then `goodbye` with reason `protocol_error` (its `error.code` `hello_required`), and the
connection is closed. The helper answers `hello` with `welcome`, or with a `reply` error `protocol_unsupported`
followed by `goodbye` with reason `protocol_error` (its `error.code` `protocol_unsupported`) and close. A handover
scheduled by that hello is announced in the reply's `details.handover` and does not change the goodbye's reason:
the goodbye says why this connection ends, and `handover` is kept for the helper stepping aside for every client.
Full examples: `fixtures/frames/reply-protocol-unsupported.json`, `fixtures/frames/goodbye-protocol-unsupported.json`.

```json
{"type":"hello","id":"1","protocol":{"major":1,"minor":0,"min_major":1},
 "client":{"app_id":"com.intuition.shenzhenpdf","app_name":"ShenzhenPDF","app_version":"26.10.12",
           "toolkit":"appkit","reveal_in":"Finder","pid":4242},
 "embedded_helper":{"version":"26.10.12-1","build_number":26101201,"protocol":{"major":1,"minor":0}},
 "capabilities":["attach.items","drop.files","drop.tabs","search.export"],
 "open_formats":["pdf","epub","xps","cbz","md","markdown"],"locale":"en-GB"}
```

| Field | Meaning |
|---|---|
| `protocol` | Highest version the client speaks, and `min_major`, the lowest major it still accepts (one major back) |
| `client.app_name` | How strings name the app: "the next time ShenzhenPDF reaches the Friends server" |
| `client.toolkit` | `appkit` or `gtk4` |
| `client.reveal_in` | The file manager's name, for "Show in Finder" |
| `embedded_helper` | The helper inside this app's bundle, or `null` (a test client); drives handover |
| `capabilities` | What this client can show or do (§ Capabilities) |
| `open_formats` | Lowercase file extensions this app opens in place: received files in them offer Open; others offer Show in Finder. `*` is every format (a phone app that opens any file with the app the phone has for it). At most 512, each at most 128 characters |
| `locale` | BCP 47; M1 ships English, so the helper accepts any value and answers in English |

Full examples: `fixtures/frames/hello.json`, `fixtures/frames/welcome.json`.

**Version negotiation.** A version is `major.minor`. Within a major, minors only add: optional fields, intents,
views, actions, capability strings. Each side speaks its own major and the one before it (`min_major` =
major − 1 once there is a major 2). The helper picks the highest major both accept, then the lower of the two
minors for that major, and announces it in `welcome.protocol`. From then on each side uses only what the
negotiated version defines. No common major: `protocol_unsupported` with `details.helper_major` and
`details.helper_min_major`.

**Handover request.** When `embedded_helper` is newer than the running helper (compared by protocol major,
then minor, then `build_number`), the running helper schedules a handover and says so in `welcome.handover`
(`scheduled`), or in the `protocol_unsupported` error's `details.handover`. This works even when negotiation
fails, because `hello`, `welcome`, `reply` and `goodbye` keep their shape in every version: a client can always
ask an older helper to step aside.

**Frozen frames.** These fields never change meaning or type in any version: `hello.type`, `hello.id`,
`hello.protocol`, `hello.client`, `hello.embedded_helper`; `welcome.type`, `welcome.re`, `welcome.protocol`,
`welcome.helper`, `welcome.handover`; `reply.type`, `reply.re`, `reply.ok`, `reply.error.code`;
`goodbye.type`, `goodbye.reason`, `goodbye.successor`.

## Capabilities

Lowercase dotted strings. Unknown ones are ignored on both sides.

| Client capability | Effect |
|---|---|
| `attach.items` | The host offers `#` items; the composer hint includes "Type # to attach" |
| `drop.files` | The host accepts dropped files; the hint ends "or drop files here"; rows carry `drop_label` |
| `send.files` | The host holds files for the person to send to someone chosen from the list without any drag (a phone's share sheet, Send project to a friend): rows carry `drop_label` as with `drop.files`, and the hint says nothing of dropping |
| `drop.tabs` | The host has its own draggable items (reader tabs); informational |
| `assistant.drafts` | The host has `/` drafts; the hint includes "/ to ask the assistant" (Assistant track) |
| `assistant.chats` | The host's AI chat may open scoped chat access; without it `assistant_*` intents fail with `not_allowed` |
| `search.export` | The host shows Friends results in its global search (Cmd+K) |
| `files.share` | A phone: `show_file` hands a received file to the system's share sheet, labelled "Share…", and offers no folder to show (the details' `received.action` is null). Settings says "this device" where a computer's says "this computer" |
| `nearby.requests` | The host can show pending requests on Nearby. Match list rows by conversation ID, keep ID verification subtitles and use the same actions. A pending request alone does not imply proximity. |
| `nearby.found` | The host shows how each person nearby was found: Nearby's rows and a friend's list row carry `found` (§ Views, `nearby`) |
| `list.menu` | The host shows each list row's `menu` on right-click, Control-click or long-press; rows carry `menu` (§ Views, `list`) |
| `files.again` | The host sends `fetch_from_friend`: a file a friend sent that is on none of the person's computers anymore carries Get again (§ Getting a file again). Without it the item says so and offers nothing |
| `mentions` | The host's views show mentions (§ Mentions): `@` in the composer, whose hint then includes "@ to mention someone", with `mentionable` on list rows and the composer's `mention_note`, and mentions in messages as links. Without it every mention arrives as plain text |
| `notifications.focus` | The host sends `set_focus` (§ Notifications) |
| `needs_you` | The host shows what a linked app needs the person for, above that app's chats (plugins/PROTOCOL.md, **A linked app needs the person**). Without it nothing of it is sent |
| `link_state` | The host shows whether a linked app's messages come in (plugins/PROTOCOL.md, **Is the link working?**). While such a client is connected and in front, links to those computers are kept |
| `notifications.ask` | The host shows the list's `notifications` banner with its `dismiss` action (macOS, iOS) |
| `background.reachable` | An Android host that can keep Friends running in the background: Settings carries `notifications.background` |
| `files.locate` | A phone app that can show a received file among the person's files (SZ Files, or another app beside it): with `files.share`, a received file carries Locate (`locate_file` with `path`) between Open and Share…; the view hands it to the host |
| `friends.guest` | An app on a phone whose Friends another app holds for every app there (ADR 0030): Settings carries no `reset` (null), no `join` and no `notifications.background`, and the list no `join`; the app holding Friends offers them |
| `transfers.progress` | The host draws a moving transfer's progress by route (§ Fast transfers): `progress` carries `routes`, `segments`, `amount_label`, `time_left_label`, `detail_label` and `finishing`, and `route_note` is null unless the Wi-Fi Direct boost has something to say. A transfer that ended carries `route_segments`, a thin bar of how it went through, when the helper kept it |
| `transfers.boost` | The host shows the Wi-Fi Direct boost's question on a transfer: its `route_note` and the actions Go faster (`boost_transfer`) and Not now (`skip_boost`) (§ Fast transfers). Without it no view of that device asks, and the device never leaves its Wi-Fi network |
| `compare` | The host scans a friend's code with the camera and shows the pages `my_code` and `compare` (§ Comparing). Only with it does `verification` carry the fields of that section, a conversation `compare_waiting`, and the device tell friends' devices that it can compare. Without it everything stays as before, with the 40 digits |

| Helper capability | Meaning |
|---|---|
| `nearby.network` | LAN and peer-to-peer Wi-Fi discovery is built in |
| `nearby.bluetooth` | Bluetooth discovery is built in |
| `host.checkin` | The helper checks in with the Friends host |
| `assistant.scopes` | `assistant_*` intents are implemented (Assistant track). Without it they fail with `unknown_intent` |
| `messages.status` | The `message_status` view is implemented (§ Views): a host can follow messages it sent without opening their conversation |
| `messages.cancel` | `cancel_message` is implemented (§ Intents): a host may offer Cancel on a message it sent while that message has not left this Mac. Without it the intent fails with `unknown_intent` |
| `mentions` | `send_message.mentions` and `add_from_mention` are implemented (§ Mentions). Without it a host offers no `@`: an older helper would ignore `mentions` and send each U+FFFC as it is, and answers `add_from_mention` with `unknown_intent` |
| `links` | Friend links and download links (§ Links): `open_link`, `add_from_link`, `receive_link`, `make_download_link`, `reset_friend_link` and `revoke_link`, and the profile's `links`. Without it they fail with `unknown_intent` and hosts offer no link items |
| `devices` | One profile on several computers (§ Devices, § Joining): the profile's `devices`, the list's `state`, `removed`, `join_requests` and rows' `kind`, the list's and Settings' `join`, the `join` view and the profile devices' `add`, the You conversation, files on another computer, and the intents `revoke_device`, `rename_device`, `fetch_from_device` and the five join intents. Without it those fields are absent, the intents fail with `unknown_intent`, and hosts show none of it |
| `files.again` | `fetch_from_friend` is implemented, and this helper serves the files it sent to a friend who asks for them again (§ Getting a file again). Without it the intent fails with `unknown_intent` and no item carries Get again |
| `compare` | § Comparing is implemented: the views `my_code` and `compare`, `scan_contact`, `scan_answer`, `compare_answer` and `compare_again`. Without it those fail with `unknown_intent` or `invalid_field`, and a host draws the QR code itself and offers the 40 digits |
| `stickers` | § Stickers is implemented. The host announces it too: only then do items carry `my_sticker` and `sticker_id` |
| `stickers.file` | `sticker_add` takes a picture's `path`, and a photo in a chat says when it is among the stickers (§ Stickers). Without it `sticker_add` with a `path` fails with `not_found`: look for it first and offer nothing of this without it |
| `received.folder` | Received files are published to a folder the person can choose (§ Views, `settings` and `received`): `data.received`'s `value`, `path` and `change`, the intent `set_received_folder` and the `received` view. Without it the intent fails with `unknown_intent`, `subscribe` to `received` with `invalid_field`, and hosts offer no Change… |
| `online` | Online friends (M2): the helper reaches friends over the Internet, and its words say so (§ Shared objects, Route, online). Absent in M1: no snapshot shows an Online or Connecting state or Internet wording |
| `conversation.preview` | The `conversation_preview` view is implemented (§ Views): a host can show a conversation the moment the person opens it, from a snapshot taken before, without marking anything read |
| `conversation.media` | `conversation_media` lists what a chat holds of one kind: photos and videos, files, links or voice messages. Only in the `welcome` of a chat app; without it the intent fails with `unknown_intent` or `not_allowed` |
| `storage.chats` | `storage` and `clear_storage`: what the photos, voice messages and files of each chat take on this device, and deleting them. Only in the `welcome` of a chat app |
| `calls.history` | Announced by the client too: a call with a friend is a line of the chat (§ Calls as lines of the chat). A client that does not announce it sees none |
| `notifications` | This helper posts system notifications (§ Notifications): `set_focus`, `set_notifications`, `allow_notifications`, the settings' `notifications` and the list's `notifications` banner. Without it those intents fail with `unknown_intent` |
| `folders.share` | Shared folders (§ Shared folders): `set_shared_folders`, `list_shared_folders`, `browse_shared`, `stat_shared` and `copy_shared`. Without it they fail with `unknown_intent` and hosts offer no sharing |
| `groups`, `groups.owner` | Groups with friends, described with their views and intents in `docs/groups.md`. In a group the person created, an entry of `members` may carry `needs_update: true`: that member cannot get the invitation before they update their app. Absent: not known, or not so. A host that does not know the field shows them as waiting |
| `push.rest.v1` | On phones, for clients that announce `push.wake.v1`: `push_rest {rest?, ask?}` asks whether the app may stop running until a push starts it again. The result is `{moving, waiting, asked, rests}`, all booleans. `moving`: a file, a call, a copy to or from another device of the person's, or a device added less than 30 minutes ago. `waiting`: something of the last day is neither delivered nor stored at the host. `rest`: if neither is the case and the app is in the background, its direct connections go now (`rests`), so that whoever writes next uses the mailbox at once; the first `push_refresh` more than 8 s later makes a new host connection instead of asking the old one. `ask`: the host is asked to push to this very device; `asked` is false without a host connection that takes it. A client that never sends `push_rest` notices no difference |
| `push.reader.v1` | On iPhones, for clients that announce `push.wake.v1`: `push_reader` answers with what a notification extension needs to say who wrote and what while the app is closed (`szfriends-reader`): `{key, device, root, url, book}`. `key` (base64) opens the mailbox items sealed to this device and does nothing else; keep it in the keychain and never in a file. `url` is where the host answers for the start of an item, or null with a host that cannot. `book` is given to `szfriends-reader` as it is: names of friends, groups and linked chats, and whether notifications show text. Ask again when `list`, `groups` or the notification settings change. `push_register` then takes `mail: 1` beside `alert: 1`; the helper leaves it out with a host that does not know it. The extension opens neither the store nor the identity, and what it reads counts as neither received nor read |
| `files.documents` | A file object may carry `document` (§ Intents, Documents): a document sent as its archive shows as the document on both sides, and arrives as the document's folder. Without it a host sends its documents' files as they are |

An M1 helper announces `nearby.network`, `nearby.bluetooth`, `host.checkin`, `messages.status`, `messages.cancel` and
`mentions`, and `received.folder` once it publishes received files to the chosen folder (`fixtures/frames/welcome.json`).

## Intents

Every intent is a client frame with `type`, `id` and the fields below, and receives exactly one `reply`. When the
connection drops before that reply arrives, the client library delivers it itself, after reporting the state
change, with the client-side code `connection_lost` (§ Replies and errors), so every reply handler still runs
exactly once. Snapshots that reflect an intent's effect are sent before its reply, so a view that clears the
composer on the reply already shows the sent message. Field types are in § Schemas; this table says what each does.

| Intent | Fields | Effect |
|---|---|---|
| `ping` | — | Liveness check; empty result |
| `activate` | — | The person opened Friends, or pressed Allow or Try Again: start Nearby (may prompt for permission the first time), restart a failing method, and read an identity that was unavailable again |
| `subscribe` | `view`, `params?` | Start receiving a view's snapshots; result `subscription`. Views: `badge`, `list`, `nearby`, `details` (`params.conversation_id`), `conversation_preview` (`params.conversation_id`, with `conversation.preview`), `profile`, `settings`, `message_status` (`params.message_ids`), `join` (§ Joining), `received` (with `received.folder`), `my_code` and `compare` (`params.conversation_id`; with `compare`, § Comparing) |
| `unsubscribe` | `subscription` | Stop |
| `set_filter` | `subscription`, `query` | Filter a `list` or `nearby` subscription by names and IDs; `""` clears. U+2011 in the query matches `-` |
| `open_conversation` | `conversation_id`, `message_id?` | Subscribe to a conversation; marks it read while subscribed. With `message_id` the window includes that message and `highlight_item_id` names it. Hold only while on screen |
| `load_earlier` | `subscription` | Grow a conversation subscription's window by 200 items |
| `send_message` | `conversation_id`, `text`, `client_token`, `attachments?`, `via_assistant?`, `mentions?` | Send text, with optional attachments (one offer each) and the friends its `@` chips name (§ Mentions) |
| `send_files` | `conversation_id`, `files`, `client_token`, `via_assistant?` | Offer files at once, one offer per file (drops on a row or the message list) |
| `cancel_transfer` | `transfer_id` | Withdraw an unaccepted offer, or stop a running transfer, either direction. Cannot retract what already arrived |
| `accept_offer` | `transfer_id` | Accept an incoming file; download starts |
| `decline_offer` | `transfer_id` | Decline an incoming file |
| `retry_item` | `item_id` | Try a failed message or transfer again |
| `cancel_message` | `message_id` | Withdraw an outgoing message that has not left this Mac (`queued` or `connecting`): it is never sent, and its conversation item says Cancelled. Fails with `stale` once it is `sending` or later (below) |
| `accept_request` | `conversation_id` | Accept a friend request |
| `decline_request` | `conversation_id` | Decline it; the person can ask again later |
| `cancel_request` | `conversation_id` | Withdraw a request this person sent |
| `send_request` | `nearby_id` | Send a friend request to someone visible in Nearby |
| `add_by_id` | `friends_id` | Send a friend request by Friends ID; result `message` says what happens next. The helper reads U+2011 as `-`, so an ID pasted from any text Friends showed works |
| `add_from_mention` | `friends_id`, `identity_key`, `name` | Add by ID for someone a mention named, which only the mention's key may answer (§ Mentions); the fields are a card action's, sent as they are; result as `add_by_id` |
| `open_link` | `payload` | A link the person opened in this app from its web page (§ Links): result `card`, shown before anything happens |
| `add_from_link` | `payload` | The friend link card's Add: a request carrying the link's invite token, which the inviter's Mac accepts automatically while the link is valid; result as `add_by_id` |
| `receive_link` | `payload` | The download link card's Download: fetch that one file from the sender's Mac into the folder received files are saved to; result `conversation_id` and `message` |
| `make_download_link` | `file`, `expires_days` | A download link for one file, valid 1, 7 or 30 days; result `url`, `link_id` and `message` |
| `reset_friend_link` | — | Stops the friend link working and makes a new one, which the profile's `links` then shows |
| `revoke_link` | `link_id` | Ends one download link at once |
| `join_profile` | `friends_id` | This computer asks to join the profile holding that ID (§ Joining) |
| `enter_join_code` | `code` | The 8-digit code another computer of the profile shows (§ Joining) |
| `cancel_join` | — | Stop asking to join (§ Joining) |
| `approve_join` | `join_id` | Approve a computer asking to join this profile; a code shows on its row (§ Joining) |
| `deny_join` | `join_id` | Turn it away, or withdraw a code shown (§ Joining) |
| `revoke_device` | `device_id` | Remove another computer from this profile, after the action's confirmation (§ Devices) |
| `rename_device` | `name` | The name this computer has in Your computers on every computer of the profile (§ Devices) |
| `fetch_from_device` | `transfer_id` | Copy here a file another of the person's computers holds (Download here, § Devices) |
| `copy_from_devices` | `device_id`?, `stop`? | Copy here every file that is only on the person's other computers, or only on that one; `stop: true` ends it (§ Devices) |
| `fetch_from_friend` | `transfer_id` | Get a file a friend sent again, from that friend, when none of the person's computers has it anymore (Get again, § Getting a file again; helper capability `files.again`) |
| `boost_transfer` | `transfer_id` | Go faster on a transfer's Wi-Fi Direct question (§ Fast transfers; client capability `transfers.boost`). `stale` once the question is gone |
| `skip_boost` | `transfer_id` | Not now on that question: it goes, and is never asked again for that transfer. `stale` once the question is gone |
| `set_shared_folders` | `conversation_id`, `folders` | The folders this friend may browse and copy from, replacing what they had (§ Shared folders; helper capability `folders.share`) |
| `list_shared_folders` | — | Every friend's shared folders, for Settings |
| `browse_shared` | `conversation_id`, `folder_id?`, `path?`, `from?` | A friend's shared folders (no `folder_id`), or what one holds at `path`; with `from`, one page of it |
| `stat_shared` | `conversation_id`, `folder_id`, `path?` | One file or folder of a friend's shared folder |
| `copy_shared` | `conversation_id`, `folder_id`, `path?`, `destination?` | Copy a file or folder of a friend's shared folder to this device |
| `set_focus` | `conversation_id` | The conversation this client's focused window shows, or `null`; no notification for it (§ Notifications) |
| `set_notifications` | `enabled?`, `preview?`, `background?`, `mobile_data?` | This device's notification switches (§ Notifications) |
| `allow_notifications` | — | Ask the system for permission to show notifications (macOS, iOS, Android) |
| `test_notification_response` | `key`, `action`, `text?` | Test homes only: a click (`open`) or a reply on a notification the sink recorded |
| `block` | `conversation_id` | Block: they cannot reconnect, send requests or offer files; turns off automatic acceptance |
| `unblock` | `conversation_id` | Undo a block |
| `remove_friend` | `conversation_id`, `delete_history?` | Take anyone but You off the list: a friend is removed without being told, an incoming request declined and an outgoing one withdrawn (as `decline_request` and `cancel_request` do), a blocked person stays blocked. The conversation stays unless `delete_history` is true, which then deletes it as `delete_history` does; a new request from either side brings the person back. The removed friend still holds this person as a friend, so when this person asks them again from Nearby, their helper answers at once with an acceptance, as `accept_request` does: both are friends again in the same conversation, no request card appears on their side, and what either had queued for the other goes, including messages the removed friend sent meanwhile. Asked again by Friends ID, their helper answers the same way, on the callback the request asks for; as with any answer to Add by ID that the host did not vouch for, this person then accepts it before they are friends again. If the removed friend removes this person too and then asks, this person gets an ordinary request to accept or decline. `not_allowed` for You; someone already off the list succeeds with no change |
| `mark_verified` | `conversation_id`, `comparison_code?` | The person confirmed the comparison codes match. `comparison_code` is `verification.comparison_code` exactly as the page showed it; only its digits count. It verifies the friend for exactly the key that code was worked out from, and while a new key waits (`key_change`) it also accepts that key. `stale` with `details.field` `comparison_code` when the code is not (or no longer) the friend's, or there is none: nothing is kept, and a new snapshot follows. Without the field (older apps) it counts only while the friend's key never changed |
| `scan_contact` | `text`, `raw?`, `camera`, `conversation_id?` | The person scanned a contact code (§ Comparing). Result § Results |
| `scan_answer` | `conversation_id`, `yes` | The answer to a `question` ("Did Ben just scan your code?"). `yes` marks the friend as checked. `stale` when there is no such question any more |
| `compare_answer` | `conversation_id`, `round`, `same` | What the person found about the three words; `round` as the view gave it. `stale` when those words are no longer on the page |
| `compare_again` | `conversation_id` | New words, while the page is open |
| `accept_key_change` | `conversation_id`, `comparison_code?` | Continue with a friend's new key without comparing; the friend stays unverified. With `comparison_code` (as the page showed it), `stale` with `details.field` `comparison_code` when another key came meanwhile |
| `set_name` | `name` | The name friends see; `""` clears it (friends then see the Friends ID) |
| `set_picture` | `picture` | An animal (`kind` `animal`, `set`, `index`) or a photo (`kind` `image`, `data_base64` or `path`, optional `crop`) |
| `set_auto_accept` | `conversation_id`, `enabled` | Accept files from this friend automatically |
| `set_received_folder` | `path` | The folder received files are saved to on this computer (helper capability `received.folder`; § Views, `settings`) |
| `dismiss_banner` | `kind` | The person read the list's one-time notice (`id_changed`); it does not come back |
| `start_visibility` | — | Visible to people nearby for 5 minutes; result `deadline`. Repeating does not extend a running deadline |
| `stop_visibility` | — | Stop being visible now |
| `search_messages` | `query`, `conversation_id?`, `limit?`, `offset?` | Local search of messages and transfer records: conversation search, and Cmd+K without `conversation_id`. No network. From library 70 on also in translations: a message whose translation the client's chat shows is found by the words of either, once, and `excerpt` is from the translation where that has all of them. Only what is translated already; a search starts no translation |
| `name_readings` | — | From library 88 on: how Chinese characters are read, for finding names in lists that a client filters itself. Result `readings`, about 190 KB, always the same: ask once per start and keep it in memory. A line for each set of readings, `zeng,ceng:` and then every character read so; without tones, `ü` as `v`, how a character is read as a surname first. An older library answers `unknown_intent`: names are then found only as they are written. A typed word is found in a name when, from some character on, each character takes some more of the word until it is used up: itself, one of its readings, the first letter of one, or `zh`, `ch`, `sh`; the last one may be begun only. A typed `u` also stands for `v`, apostrophes don't count, and spaces and signs beside a Chinese character are passed over. The library filters its own lists the same way (`presentation/names.rs`). Meant for names, not for messages |
| `conversation_media` | `conversation_id`, `kind`, `before?`, `limit?` | A page of one kind of a chat's items, newest first: `media` (photos, videos and GIFs, without stickers), `voice` (voice messages), `files` (every other transfer except stickers, in any state) or `links` (messages, captions and cards with a web address). An item can be of two kinds. `conversation_id` is a friend, `you`, a linked chat (with `chats.linked`) or `group:<group_id>` (with `groups`); any other is `not_found` with `field` `conversation_id`. It answers once and is no subscription. It marks nothing read and gets no photo or file: `file.path` is null where the file is not on this device |
| `storage` | — | What each chat's files take on this device, the largest first. Answers once |
| `clear_storage` | `conversation_id?`, `kinds` | Deletes the received photos and videos (`media`), voice messages (`voice`) or files (`files`) of one chat, or of all when `conversation_id` is left out, on this device only. No message is deleted: a friend's file then reads "Moved or deleted", with Get again where that is possible, and one of a linked chat waits with Download. Left alone and counted in `kept`: what is on its way or waits for an answer, files in You, and copies of what the person sent. A group's chat is named `group:<group_id>`, has a null `avatar` without a picture, and its files wait for a tap (`accept_offer`) once cleared; there, what another member still waits for stays too. Files saved to Downloads or another folder of the person's are neither counted nor deleted |
| `assistant_open_scope` | `scope` | Open scoped chat access for one assistant request: `scope.kind` `conversations` with `scope.conversation_ids`, or `all` |
| `assistant_search` | `scope_id`, `query`, `limit?` | Search within the scope; bounded excerpts |
| `assistant_read` | `scope_id`, `message_id`, `before?`, `after?` | Messages around one message within the scope |
| `assistant_close_scope` | `scope_id` | End the scope (also ends with the connection or after 10 minutes) |
| `delete_history` | `conversation_id?` | Delete one conversation's history, or all history without it, on every device of the profile (sync carries the deletion; ADR 0014). With `group:<group_id>` one group's, where the group's `features` have `delete`; before capability `chats.delete` that answers `not_found`. Keeps friends, memberships and received files |
| `reset_friends` | `confirm` | `confirm` must be `"reset"`. New identity and ID; deletes friends, history and pictures; keeps received files |
| `disable` | — | This app turned Friends off; the helper exits at once if no other app with Friends on is connected |

**Client-side actions, not intents.** Copying an ID uses the ID string in the snapshot. Navigating back is the
view stack's own business. Opening, importing and revealing a received file go through the host adapter with the
`path` in the snapshot. Opening system settings maps `settings_target` to a platform URL in the view. Enabling
Friends is the app's own setting (ShenzhenPDF's `friends.enabled`): the app spawns the helper and connects, and
there is no `enable` intent because an app with Friends off has no connection to send one on.

**Files.** `send_files.files[]` and `send_message.attachments[]` are file objects:

```json
{"path":"/Users/tester/Documents/Supplier contract v3.pdf","display_name":"Supplier contract v3.pdf",
 "revision":{"source":"com.intuition.shenzhenpdf","document_id":"d_7f3a","revision_id":"r_0412",
             "label":"version saved today, 14:02","sha256":"<64 hex>","size":2516582}}
```

On receipt the helper binds each file to an immutable snapshot at once (an APFS clone, or a copy). With a
`revision`, the snapshot's size and SHA-256 must match it, or the intent fails with `source_changed` and nothing
is sent: a newer source is never substituted. `revision` is optional or `null` for plain files, whose bytes at
that moment are what the person meant. Folders fail with `folder_not_supported`; views refuse them while
dragging, before any intent. All files of one intent are checked before any is offered: one bad file sends none.
`send_message` with an empty `text` and attachments offers only the files, as `send_files` does: no message item is
written or sent, so the friend sees no empty message above them, and `result.message_id` is `""`.

**Documents.** With the helper capability `files.documents`, a host may send a document together with what belongs to
it (ShenzhenPDF: a Markdown document, its comments file and the pictures and files it uses) as one archive: a file
object whose `path` is the archive, whose `display_name` is the document's own name ("Report.md") and which carries
`document`, the counts of what the archive holds besides the document (`comments`, `pictures`, `files`, whole numbers
from 0 to 10,000, absent meaning 0). The archive is a stored .zip (no compression, no encryption, no links) whose
every entry is in one folder named after the document ("Report/"), holding the document ("Report/Report.md") and the
rest at the relative paths the document uses; no name is absolute, hidden or has "." or ".." components. The helper
checks the snapshot is such an archive of that document; one that is not goes as an ordinary file under the archive's
name ("Report.zip") rather than failing the send. `make_download_link` takes such a file as the archive it is ("Report.zip"):
a browser keeps a file, not a folder.

Both conversations show the document: the transfer's `file.name` is "Report.md", its `kind_label` the document's, and
its `meta_label` says what comes with it ("With comments and 3 pictures · 24 KB"). The friend's helper, once the bytes
are verified, places the document's folder where received files go, "Report" or "Report (2)" when that name is taken,
never replacing anything: unpacked out of sight beside its final place, every file and folder quarantined, then renamed
into place whole. The received item's `file.path` and Open (`open_file`) are the document inside that folder, Show in
Finder (`show_file`) the folder itself, and the `received` view lists the document. An archive that turns out not to
be one is kept whole under the archive's name, and the item then shows that name. On the wire Name stays the archive's
and Document says what it is (ADR 0001, amendment 10): a helper without `files.documents` keeps "Report.zip", whole,
and shows that name; so do the person's other computers, which copy the archive's bytes (§ Devices).

**Idempotency.** `client_token` (16 to 64 characters, random per press of Send) makes `send_message` and
`send_files` safe to retry after a reconnect: the helper returns the earlier result instead of sending twice.

**Via the assistant.** `via_assistant` `true` on `send_message` or `send_files` says the host's assistant wrote it
for the person, who then sent it: in ShenzhenPDF, a message the assistant prepared in AI chat for a friend the person
named with an `@` chip, or for a `/` command in a conversation, sent with Send on the assistant's card or proposal.
The assistant never sends by itself; every such message waits for that Send. It is absent or `false` for everything
the person writes themselves, including a proposal they moved into the composer with Edit. Only a client that
declared `assistant.chats` or `assistant.drafts` may set it; any other gets `not_allowed`. The flag travels with the
message and each offer (the session frames' ViaAssistant field, ADR 0001), both helpers store it, and the
conversation item on each side carries `assistant_label` (§ Views, `conversation`), so both people see it came via
the assistant. The helper checks nothing else about the assistant: which friends a request may send to, what it may
attach, how many sends it makes and that each waits for the person's Send are the host's tool layer's rules
([ai-agent-capabilities.md](../docs/plans/ai-agent-capabilities.md) § 1), because only the host knows what the
person asked for. Retrying with the same `client_token` returns the earlier result whatever `via_assistant` says.

**Cancelling a message.** `cancel_message` takes the `message_id` `send_message` returned, which is also the message
item's `item_id`. While the message is `queued` or `connecting` and was never written to a connection, nothing of it
has reached the friend: the helper removes it from what it will send, so the friend never receives it, and keeps it
in the history with `status` `cancelled`. From `sending` on it may already be on the friend's Mac, and it cannot be
taken back: the reply is `stale` with `details.state` `sending` or `delivered` and a `message` saying so ("Mei
already has it, so it can’t be cancelled."), and the item keeps its status. The same holds for a
message written to a connection that dropped before the friend's Mac acknowledged it: it is `queued` again, but that
Mac may have stored it, so the reply is `stale` with `details.state` `sent` ("Mei may already have it, so it
can’t be cancelled.") and the item no longer carries Cancel. A message already cancelled answers `ok` again, so retrying
after `connection_lost` is safe. Files sent with the message are offers of their own, each withdrawn with
`cancel_transfer`. The conversation's queued and connecting messages carry Cancel as an action until then (§ Views,
`conversation`), and a host surface such as ShenzhenPDF's AI chat card offers it too when the helper announces
`messages.cancel`.

**Assistant commands (`/`).** Nothing on the wire is specific to them; a host that offers them declares
`assistant.drafts`. In a conversation, the host passes the person's `/` command to its own assistant, which may read
that one conversation through an assistant scope (below). A command never sends by itself. It either prepares a
draft, which fills the composer and goes, if the person presses Send, as an ordinary `send_message` without
`via_assistant`; or, when the command asks to send, it proposes a message, shown above the composer exactly as it
will be delivered, with the file names visible, Send and Edit. Send sends exactly that text and those files with
`send_message` (or `send_files`) and `via_assistant` `true`; Edit moves them into the composer as a draft. Progress
and Cancel stay in the host. The host always sends to the open conversation's `conversation_id`, whatever the
assistant's output says, and attaches only files the person chose with `#` or by dropping.

**Assistant scopes.** The host's AI tool layer opens a scope only for a request that explicitly brought chats in
(`@Mei`, `@All Friends chats`, or `/` inside a conversation) and passes the `scope_id` to the tools of that one
request. Every `assistant_search` and `assistant_read` is limited to the scope's conversations; a request
without a scope has no Friends tools at all. Results are bounded excerpts with sender, time and a message
reference, never whole histories. Only clients that declared `assistant.chats` may open scopes.

## Replies and errors

```json
{"type":"reply","re":"7","ok":true,"result":{"subscription":"s_3"}}
{"type":"reply","re":"8","ok":false,"error":{"code":"folder_not_supported",
 "message":"Folders can’t be sent yet.","retryable":false,"details":{"path":"/Users/tester/Site visit"}}}
```

`re` is the intent's `id`. `result` is present when `ok` is true (an empty object when there is nothing to
return); `error` when it is false. `error.message` is display-ready text for the person, or `null` when the view
has nothing useful to say (protocol errors). `details` carries machine-readable context.

| Code | When | Retryable |
|---|---|---|
| `bad_frame` | Not a JSON object, or no usable `type`/`id` (sent in `goodbye`; connection closes) | no |
| `frame_too_large` | Over 8 MiB (sent in `goodbye`; connection closes) | no |
| `hello_required` | Any frame before `hello` | no |
| `protocol_unsupported` | No common major | no |
| `unknown_intent` | Intent not defined in the negotiated version, or in a family whose helper capability is absent | no |
| `invalid_field` | Missing or malformed field; `details.field` names it | no |
| `not_found` | Unknown conversation, transfer, item, subscription, nearby or scope id | no |
| `not_allowed` | Not possible in the current state (accepting a settled offer, sending to a blocked person) | no |
| `rate_limited` | Too many requests or offers; `details.retry_after_seconds` | yes |
| `too_many_subscriptions` | Over the per-connection limit | no |
| `identity_unavailable` | The identity key cannot be read; only `reset_friends` and reads work | no |
| `name_invalid` | Empty after trimming where a name is required, too long, or control characters | no |
| `id_invalid` | Not a Friends ID (a word is not in the list) | no |
| `id_is_yours` | `add_by_id` with this person's own ID | no |
| `already_friends` | Request to an existing friend | no |
| `blocked` | The other person is blocked by this person | no |
| `not_friends` | Messages or files to someone who is not a friend | no |
| `file_missing` | A path does not exist or cannot be read; `details.path` | no |
| `folder_not_supported` | A path is a folder; `details.path` | no |
| `too_many_files` | Over the per-intent limit | no |
| `source_changed` | A bound revision no longer matches its file; `details.path` | no |
| `disk_full` | Not enough space to snapshot or receive | yes |
| `picture_invalid` | Not a decodable image, or over the limits | no |
| `scope_invalid` | Unknown, expired or closed assistant scope, or a message outside it | no |
| `stale` | Acting on an offer, request or message that changed meanwhile; the next snapshot shows its state. For `cancel_message`, `details.state` says where the message already is (`sending`, `delivered`) or may be (`sent`) | no |
| `mention_mismatch` | `add_from_mention` for an ID this person's own data gives to another key: one of their friends holds it, or the Friends host vouched for someone else (§ Mentions) | no |
| `link_offline` | `receive_link`: the Mac the file comes from is not connected to the Friends host now, or did not answer (§ Links) | yes |
| `link_changed` | `receive_link`: the sender's file changed after the link was made, so the link no longer delivers it | no |
| `link_failed` | `receive_link`: no connection opened, or what arrived did not match the file; nothing was kept | yes |
| `too_many_links` | `make_download_link` while 50 download links are live, the Friends host's limit | no |
| `friend_offline` | `browse_shared`, `stat_shared`, `copy_shared`: the friend's device was not reached, or did not answer within 15 seconds (§ Shared folders) | yes |
| `friend_unsupported` | `browse_shared`, `stat_shared`, `copy_shared`: the friend's app does not share folders yet (§ Shared folders) | no |
| `internal` | A helper bug; logged with detail, shown as a generic failure. `reset_friends` that could not remove the stored identity sends `details.reason` `identity_not_removed`: nothing was changed, and the message says so | yes |
| `not_ready` | Client-side only: the client is not connected, nothing was sent | yes |
| `connection_lost` | Client-side only: the connection dropped while the intent waited for its reply | yes |

**Client-side codes.** The helper never sends `not_ready` or `connection_lost`. `not_ready` is the send call's
own failure (`SZFRIENDS_ERR_NOT_READY`); `connection_lost` arrives as a `reply` frame the client library makes
for each intent still waiting when the connection drops, with `message` `null`, `retryable` `true` and empty
`details` (`fixtures/frames/reply-connection-lost.json`). Views show the host's connection line rather than a
message of their own (§ Principles). The two differ in what the person may assume. After `not_ready` nothing
happened. After `connection_lost` the intent may or may not have taken effect: `send_message` and `send_files`
are safe to send again with the same `client_token` (§ Intents, idempotency), and for anything else the snapshots
after the reconnect show what happened.

**Goodbye.** The helper sends `goodbye` before closing a connection on purpose: `handover` (with `successor`),
`shutdown` (logout, system shutdown, signal), `protocol_error` (with `error`: `bad_frame`, `frame_too_large`,
`hello_required` or `protocol_unsupported`), `reset` (Reset Friends; reconnect and subscribe again),
`too_many_clients`. A connection that closes without `goodbye` is a crash; reconnect.

## Snapshots

```json
{"type":"snapshot","subscription":"s_3","view":"list","rev":42,"data":{ "...": "..." }}
```

- After a successful `subscribe` or `open_conversation`, the helper sends the first snapshot before the reply,
  then a new full snapshot whenever the view's data changes. `rev` starts at 1 and increases by one per snapshot
  on that subscription. Snapshots are always complete; there are no diffs, so a view replaces what it shows.
- The helper sends nothing when the data did not change, at most 10 snapshots per second per subscription, and
  transfer progress at most 4 times per second. While visible, `nearby` updates every second for the countdown;
  time labels refresh at midnight and when a label's wording changes ("Today" becomes "Yesterday").
- Every documented field is always present. A field that does not apply is `null`, never absent, so views can
  rely on the shape; fields added in later minors may be absent when talking to an older helper, and the fields
  § Mentions ties to the `mentions` capability are absent for a client that did not declare it.
- Conversation snapshots hold a window of the newest 200 items, oldest first; `has_earlier` says more exist.

## Views

Each view's exact fields are in § Schemas. This section says what they mean and how views use them. The golden
fixtures in `fixtures/snapshots/` show every view in the mockup states; those named `online-*` show them as a
helper that announces `online` sends them (§ Shared objects, Route, online).

### `badge`

The count on the Friends button: rows waiting for an answer (incoming requests, incoming offers, key changes),
identical in every window because the helper owns it. `label` is `""` at zero, `"99+"` above 99.
`accessibility_label` reads "Friends" at zero, "Friends, 2 waiting for you" otherwise.

### `list`

The Friends tab: everyone in one list sorted by latest interaction of any kind (message, file, request,
acceptance). There is no separate inbox; requests and offers are rows.

- `rows[].waiting` is set when the row waits for this person's answer; views show `waiting.label` in place of the
  route icon and emphasise the subtitle. `subtitle` says what is waiting ("Wants to be friends", "Answered your
  request for tulip‑canyon" for an Add by ID answer no host confirmed, "Sent you Site photos.pdf") or shows the
  latest message or file, never an event: "You: Sent the drawings", "Mei: Can you check pages 3–5?", a file as
  "You: 📎 report.pdf", a voice message ("Voice-…m4a") as "You: Voice message", several sent together (a minute apart at most) as "Mei: 3 files", and "No messages yet" when
  there is none. Only a status saying it did not arrive shows, and leads ("Not sent · You: hello"), so truncating a
  narrow row never cuts it; the route icon already says whether the friend is reachable. Views truncate at the end
  and draw the line of a row with `unread` in the text colour (or heavier) rather than the secondary one.
- For a client with `calls.history` the subtitle is the call's line ("Missed voice call") when nothing was written or
  sent after it, without a name in front.
- `rows[].newest_state` is there only when the newest message or file is the person's own: `waiting` (still only on
  this device: not sent yet, or a file that is offered and not taken), `sent` (it has left: it lies on the relay for
  them, or the linked app took it), `delivered`, or `failed` (also a file they declined). Absent after theirs, after a
  call, and for what was cancelled or taken back. Entries of `groups` and rows of linked chats have it too; in a group
  `sent` means that at least one member has it or its creator passes it on, `delivered` that all have it. A value a
  client does not know shows nothing.
- `rows[].id_confirmed` is true when the Friends host confirmed that this person holds the Friends ID (ADR 0005,
  attestation): several people may answer one Add by ID, and only the holder's answer carries it. Views mark the
  row (a small check beside the title) with `id_confirmed_label` as its tooltip and accessible name; it is `null`
  when `id_confirmed` is false. It says nothing about who is at the keyboard; comparing codes does.
- `rows[].route` drives the small route icon (by `method`, else `kind`; § Shared objects, Route) and its tooltip
  (`label`). It describes the connection, not the friendship: a request found nearby has a live session and shows
  it. Kind `none` means there is nothing to show (a request by ID that has never connected) and draws no icon.
  `unread` shows the row marker. `blocked` rows stay in the list so they can be unblocked.
- `rows[].style` is how the row is drawn: `normal`, or `muted` for someone the person blocked (a faded avatar and
  the title in secondary text, still a full row that opens the conversation). The helper decides the look so views
  never infer it from other fields; a view draws a style it does not know as `normal`.
- `rows[].drop_label` ("Send to Mei") is what the row says while files are dragged over it; `null` means the row
  refuses drops (requests, blocked people). A row that refuses says why in `rows[].drop_refusal` while files are
  dragged over it ("Lena isn’t your friend yet", "You blocked Jonas"); it is `null` on rows that accept drops, and
  on every row when the client did not declare `drop.files`. A client that declares only `send.files` gets
  `drop_label` on the rows that take files, for choosing who receives files it holds, and no `drop_refusal`.
- `rows[].actions` are buttons on the row itself, so a friend request can be answered from the list: Accept,
  Decline and Block on an incoming request, and none on any other row (an empty array). Views draw them in place
  of the time, the waiting label and the route icon: a button with `title` shows that word (Accept, Decline), so
  a first-time reader tells Decline from Block; one without is a round icon button by `icon` (`block` a circle with
  a slash; `accept` a check and `decline` a cross for helpers that send no title). `label` ("Accept Lena Weber’s
  request") is each button's tooltip and accessible name; a view hides an action or icon it does not know. Pressing one sends its intent
  with the row's `conversation_id`; the rest of the row still opens the conversation. Accepting from the list
  leaves the person unverified until codes are compared in their details.
- An action with `arm` needs a second click, so a stray click cannot block someone: the first click turns the
  button into a pill showing `arm.label` ("Block?") in the destructive color, with `arm.accessibility_label` as
  its tooltip and accessible name, and sends nothing; a second click within `arm.seconds` sends the intent. The
  pill turns back into the icon when that time passes, on Escape (which then closes nothing else), or when the
  pointer leaves the row. Block carries `arm` wherever it appears in the dropdown, on these row buttons and on
  every action button (§ Shared objects, Action), so it behaves the same everywhere.
- `banner` is a notice at the top of the list: the one-time "Your ID changed to
  walnut-garden because walnut-valley was taken." (its action sends `dismiss_banner`), an unreadable identity with
  its reset action, or `update_required`: online Friends needs a newer app, or another app on this Mac
  already updated the Friends data and this helper cannot read it (ADR 0003); the text says which.
- A conversation has a `banner` only while an app is too old; show its `text` above the composer. `update_required`:
  this app; the way to update it belongs beside the text. `friend_update_required`: every device of the friend that
  said its release; there is nothing to press. Writing stays possible: messages and files wait on this device and go
  by themselves once an app that reads them answers. Neither has an `action`.
- `name_prompt` appears until a name is chosen: an inline field at the top of the list that never blocks it.
- `join`, with the helper capability `devices`, offers using the person's existing profile here instead (§ Joining,
  Offering it): views draw it in the name prompt's card while `name_prompt` shows, else as a card of its own above
  the rows or the empty state.
- With the helper capability `devices`: `state` (`normal`, or `device_removed` with `removed`, § Devices),
  `join_requests` above the rows (§ Joining), and each row's `kind`, `you` for the You conversation (§ Devices).
- `empty` replaces the rows when there are none, or when a filter matches none.
- Someone the person removed (`remove_friend`) is off the list: no row, and nothing of theirs counts on the badge
  or as waiting, until a new request from either side, an acceptance or an Add by ID brings them back. Their
  conversation and details still open (from search, or a view already showing them), and the `nobody` empty state
  counts only the people still listed.
- `rows[].menu` (clients that declared `list.menu`) is what the row's context menu offers, on right-click or
  Control-click, or a long-press on touch screens: one `remove_friend` action, labelled "Remove", or "Cancel
  request" on a request this person sent, drawn destructive, with a `confirm` that says what happens to that
  person, and, when there is history with them, the `option` to delete it too (§ Shared objects, Action). The You
  row's menu is empty. Without `list.menu` rows carry no `menu` key. Views show no menu when it is absent or empty,
  send the action with the row's `conversation_id` (and `delete_history: true` only when the option is ticked), and
  hide the row as soon as they send it, showing it again if the intent fails. The Delete key on a selected row runs
  its first `menu` action, with its confirmation.
- `rows[].mentionable` (clients that declared `mentions`) says whether the `@` picker offers this person: a friend
  with a Friends ID. The picker is a second `list` subscription filtered with `set_filter` as the person types.
- `footer` is the name friends see (`name` `null` until chosen, then `name_placeholder` shows), the ID line with
  Copy, and Add by ID, which opens the profile view. Copy copies `friends_id`, never `id_label`. `id_note` is
  `null`: a note while the ID was unreserved raised a question it could not answer, and a changed ID is the
  `id_changed` banner. `id_ready` is `false` while a new profile's ID is not confirmed (§ `profile`, `setting_up`):
  `id_label` then says so ("Setting up your ID…") without an ID, and there is nothing to copy. Absent means `true`.

### `nearby`

The Nearby tab: the visibility action, then people as each method reports them.

- `visibility.state` is `hidden` (the action makes the person visible for 5 minutes), `visible` (countdown in
  `remaining_label` with Stop) or `unavailable` (no method can advertise). Expiry, sleep and disabling never
  extend the deadline. While `alert` is up and nothing can advertise, `unavailable` has no `body` and no `action`:
  the card already says what is wrong and has the one button that fixes it, and views show nothing for it.
- `methods[]` has one entry per discovery method, `network` (LAN and peer-to-peer Wi-Fi) and `bluetooth`, each
  with its own state. Each unavailable method is distinguished: Local Network access denied, Wi-Fi off,
  Bluetooth access denied, Bluetooth off, failing, and (state `unavailable`, its own label) no Bluetooth on this
  computer. While the identity is unavailable (the list's `identity_unavailable` banner) nothing runs: both methods
  are `not_asked` and say they start once Friends is reset, visibility is `unavailable` and says the same, and there
  is no `alert` or `note`, because nothing was refused.
- Buttons that start or retry Nearby send `activate` (§ Intents), the same intent a view sends when Friends opens:
  Allow on the card shown while nothing has asked for access yet, and Try Again beside a method that is failing.
- `alert` is the one prominent card, used when the method most people rely on is unavailable (Local Network
  denied, Wi-Fi off, or the network failing), with the one action that fixes it; with Wi-Fi and Bluetooth both off
  it names both. Nothing else on the tab repeats or contradicts it. `note` is one quiet line when a method is
  unavailable but others work: "Bluetooth is off. People nearby without Wi-Fi won’t appear." Under a card it says
  only that Bluetooth still finds people ("Still looking over Bluetooth."), which changes what the person can do;
  anything else wrong with Bluetooth would be a second problem with a second button, so it is `null`.
- `status` is the small "Still looking" indicator beside the people header, shown only while people are listed;
  an empty pane says whether it is looking itself, so the two never show together.
- `people[]` are friends nearby (with `conversation_id`; clicking opens the conversation) and strangers who are
  visible (with `nearby_id` and a Request action). One row per person, however many methods see them.
- `empty` replaces the people when there are none, and says why: `searching` (a method is starting, or started
  working less than 8 seconds ago: a first result takes that long), `nobody` visible, `unavailable` (only while
  the identity is unavailable), or `no_match` for a filter. It is `null` when no method works or starts: the card
  then says why nobody shows, and views show no people section at all. Its `body` is `null` while a card is up,
  because the card already says what to do; the helper rebuilds the snapshot when `searching` turns into `nobody`.
- `people[].found` (clients that declared `nearby.found`) says how this person was found: `methods`, every
  discovery method that sees them now, in the order `lan` (the local network), `p2p_wifi` (direct Wi-Fi) and
  `bluetooth`, and `label`, their names joined ("Local network", "Local network and Bluetooth"). Views draw one
  route icon per method (the same icons as `route`, § Shared objects) and the label on the row. It is `null` when
  no method sees the person, and the row's `accessibility_label` then ends without it; otherwise it ends "Found over
  Local network and Bluetooth". A friend's `list` row carries the same `found` while they are nearby, and `null`
  otherwise, as every other row does; there views draw the icons under the time with the route's icon (each method
  the route's icon does not already show; while the route is `offline` or `connecting`, the found icons in place of
  the route's), with the route's `label` and this `label` as their tooltip, so the latest message keeps its line.
  Without `nearby.found` neither carries the key.

### `conversation`

One friend's history and composer, or the request card for a pending request.

- `header` is the centered name and route line; clicking it opens `details` when `details_available`. Views draw
  `header.route`'s icon before `subtitle` and its `label` as the line's tooltip. For a blocked person the line says
  "Blocked" and the route is kind `none`, so no icon stands before it. `accessibility_label` says the name, the
  line and, when it opens details, "show details" ("Mei Lin, nearby, over Bluetooth, show details").
- `back` is the back arrow's badge: rows waiting elsewhere, not counting this one. Every view below the list
  (conversation, request, `details`, `profile`) carries it, counted the same way, so the count on the arrow always
  matches what waits in the list.
- `items[]` run oldest to newest: `day` separators, `message`, `transfer` (one per file, with its whole life:
  offered, receiving, received, declined, cancelled, failed) and `event` ("You are now friends").
- `has_earlier` says older history exists. Views then show a control above the oldest item labelled with the
  static string `load_earlier`, and may also load when the person scrolls to the top; either sends `load_earlier`.
- Views keep a history at its end when it was there, and take it to its end when the person sends something (an
  `out` item arrives after the newest one), from wherever they had scrolled. A history scrolled up stays put as
  items arrive below; once messages or files from the friend (`in` items) arrive there, a pill over its bottom says
  so with the static string `new_message`, or `new_messages` with {count}. Clicking it scrolls smoothly to the first
  of them; the pill goes once that item is in view.
- A failed item's `status.label` or `status_label` says why from the person's side ("Not delivered. Stopped trying
  after 30 days.", "Not sent because you removed Priya"), and it carries Try again (`retry_item`) only when trying
  again can work: not for a file that is no longer available or that the other Mac could not accept, and not while
  sending to that person is impossible (blocked, no longer friends, or a key change still to review).
- A message's `time_label` is `null` when it came less than 5 minutes after the message before it, so a burst
  reads as one exchange; the first message under each day separator always has one, transfers and events always
  have theirs, and every item's `accessibility_label` says its time. Views leave the time line out, not blank.
- Outgoing messages carry `status` (`queued`, `connecting`, `sending`, `delivered`, `failed`, `cancelled`) with a
  label written for the person: "Delivered" means it reached their Mac, not that it was read; "Cancelled" means the
  person withdrew it before it left (`cancel_message`), so the friend never gets it. While a message is `queued` or
  `connecting` its `actions` hold Cancel (`cancel_message`); from `sending` on they do not, because it may already be
  on the friend's Mac.
- A message's `text` is exactly what its sender typed, and `text_format` says how to show it: `markdown` (every
  message in this version) is Markdown source, which the host renders with its own Markdown renderer at chat scale
  (the views ask the host; ShenzhenPDF uses the reader's engine). A host without a renderer shows `text` as plain
  text or draws `segments`, the same text with its links found; a view shows a format it does not know as plain
  text. Rendering never fetches anything by itself: a remote image shows a placeholder naming its host until the
  person asks to load it, a link shows its destination before it opens, raw HTML shows as text and never runs, and
  tables, math and diagrams keep their time and size limits, so a hostile message cannot stall the view.
- A message's mentions show resolved for the reader (§ Mentions): `text` links each to `szfriends:mention?ref=<n>`,
  `mentions[n]` (present only when one shows as a link) says who it is and what a click does, and the segment with
  `mention` `n` carries its label for a host without a renderer. `text` is otherwise exactly what the sender typed.
- `assistant_label` is set on a message or transfer that came via the assistant (`via_assistant`, § Intents): "Via
  the assistant" on what this person sent, "Via Kenji’s assistant" on what the friend sent. It is `null` on
  everything else. Views show it as a quiet line beside the item's status; `accessibility_label` already says it.
- Transfers carry `status_label`, optional `route_note` ("Over Bluetooth, about 6 min" when the route is slow, so
  the person can accept now or wait), `progress` while moving, and `actions` (Accept, Decline, Cancel, Open, Show
  in Finder, Try again). Open appears only for formats in the client's `open_formats`.
- A received file's `status_label` says where it was saved: "Saved to Downloads" (the default Downloads, Android's
  public Downloads too), "Saved to From friends" (another folder, by its name), or the app's name for iOS's Files
  ("Saved to Shenzhen 3D"); its `accessibility_label` ends the same way ("…, saved to Downloads"). A file the helper
  kept in its own folder (files from before `received.folder`, or one no folder could take) says "Received".
- A transfer's `thumbnail` is the file's preview, which views show in place of its type icon, on both sides and
  before the file is accepted (§ Thumbnails). `null` means there is none, and views draw the type's icon themselves
  from `file.type_identifier`, or from `file.extension` when a toolkit has no use for the identifier.
- `highlight_item_id` names the message to scroll to and highlight after a search or a citation.
- A file another of the person's computers holds is a transfer in state `on_device` with Download here, then
  `fetching` (§ Devices). The conversation `you` is the person's own (§ Devices, You). A file no longer where it was
  saved is `missing`, and a friend's file can then be fetched from that friend again (`fetching`, or `gone` when they
  no longer have it; § Getting a file again).
- `request` replaces history and composer while a request is pending: the comparison code both screens show,
  with Accept, Decline and Block (incoming, Block destructive and armed), or Cancel request (outgoing).
  `comparison_code` is `null` when no session has derived one yet; `code_prompt` then says when it will be
  possible. An answer to this person's own Add by ID that the Friends host could not confirm comes as an incoming
  request too, because anyone nearby who heard the request could have sent it: its title and footnote say so, and
  the person accepts it, compares codes or declines it like any request. Until then that person is not a friend and
  cannot find this Mac in later presence windows (ADR 0004, Review amendments).
- `composer`: `visible` false hides it (pending requests); `enabled` false disables it with `note` saying why; `note`
  also says when queued messages will go ("Messages and files send when Priya is nearby with ShenzhenPDF, Shenzhen Files
  or Shenzhen 3D open."). It names every app that runs Friends, not the app showing it, because a message goes out while
  Friends runs on a computer of each person, and any of these apps open on a computer runs it, so every app shows the
  same sentence. Every string that names the apps does so through the catalog's one list. The same sentence is the
  static string `queued_note`. `mention_note` (clients that declared `mentions`) is the line under the `@` picker,
  `null` while the composer is disabled.

### `conversation_preview`

The `conversation` view's data for a conversation the person may open next, for a helper that announces
`conversation.preview`: the same fields, with a window of the newest 60 items (`has_earlier` says whether more exist).
It is not the conversation being open: it marks nothing read, counts for no notification (§ Notifications), and asks
no session of the friend. A host subscribes while the pointer rests on a row and once for the first rows the list
shows, keeps the last snapshot, and draws it the moment the person opens that conversation; `open_conversation`'s
snapshot replaces it as soon as it comes. A host never shows a preview as the conversation in any other way.

### `details`

A friend's details, opened from the conversation header: ID with Copy, verification (comparison codes),
**Accept files from Mei automatically**, received files, Delete chat history, Remove and Block.
`verification.comparison_code` for a friend is 40 digits in eight groups of five, worked out from the keys both are
reached with now (ADR 0001 § Comparison number), so it needs no connection and both sides show the same; `null` when
it cannot be worked out, and then there is no action either. An app sends it back with `mark_verified`. For a pending
request it is the request's own six digits, while connected. `key_change` appears when the friend presented a new key,
nearby, over the internet or with a message left while they were away, which is never accepted silently (every place a
key arrives: ADR 0001): `state` is
`unverified` from that moment, nothing is sent to them, and `verification` already has the new key's code. Verifying
again takes comparing again; continuing does not bring it back, and its action carries a `confirm` that says what the
person risks. It also appears, without a code to compare, when something came in the friend's name that their key did not
sign: then `accept_key_change` ("Continue anyway") is `secondary`, and its `confirm` says to ask them first. After that
`comparison_code` stays `null` and `mark_verified` is `stale` until the friend has been connected; then the code appears
by itself. `auto_accept.available` is false for blocked people. Delete
chat history comes first in `actions`, for anyone whose details show: `delete_history` with the details'
`conversation_id`, behind a `confirm` that says what goes (the messages and file history with that person, from this
Mac, and anything still waiting to go to them) and what stays (the person as friend or blocked, their own copy, files
received, and, for a client with `assistant.chats`, AI chat answers that quoted the chat), as Settings' Delete
history says for every chat. Delete chat history and Remove friend carry a `confirm` and every Block an `arm`, all
drawn destructive. Remove friend asks what the list's menu asks for a friend ("Remove Mei?"), with the option to
delete the history too when there is some, and takes the friend off the list (§ Views, `list`). `id_confirmed` and `id_confirmed_label` mean what they mean on a
list row; views show the label under the ID line.

### Comparing

With the capability `compare` on both sides: is this really Ada? There are two ways, and both end in the same mark. All
texts come from the helper.

**Scanning.** `my_code` is the person's own code. The host draws it from `squares` (base64; `size` rows of `size`
squares, row by row, eight to a byte, the highest bit first, 1 is dark), with a light edge four squares wide, and never
makes its own from `friends_id`: every reader gets the username from it, and this app also learns whose code it is. The
code changes each time the page opens and after somebody scanned it, so it is drawn again with every snapshot and never
kept. A code that is shared or saved as a picture is made from `friends_id` alone, as before. All fields are null until
the username is certain. `question` appears when somebody's phone says that it saw the code: the host asks at once, over
the page.

After a scan the host sends `scan_contact` with the `text` the reader gave, `raw` (base64: the reader's raw data bytes,
before the text was decoded: on iPhone and Mac `CIQRCodeDescriptor.errorCorrectedPayload`, on Android ZXing's
`getRawBytes()`) and `camera` true. For a picture from the gallery `camera` is false: it finds the person and checks
nothing. `conversation_id` goes along when the scan began on a friend's page, and only a code of that friend counts then.
The host shows `title` and `text`; `result` says what else to do:

- `checked`: the friend is marked, on this side. `verification.body` says when their phone has confirmed it.
- `wrong`: the code belongs to somebody else than the chat does. A warning, and the contact page keeps it.
- `other`: another person's code. Nothing changes.
- `friend`, `unavailable`: a friend, but there was nothing to check with. Nothing changes. Without `conversation_id` the
  host opens the chat after `friend` and `checked`; `friend` then has no `title` and no `text`, for nobody asked for a
  check.
- `own`: the person's own code; no `text`, no `conversation_id`.
- `new`: nobody the person knows. The host goes on with `friends_id` as it does today. If they become friends, the scan
  counts from its own time.

**Three words.** `compare` is a page both people have open at the same time. Being subscribed to it is being on it: a
host subscribes when the page opens and unsubscribes when it closes or the app goes to the background. `state` is
`waiting`, `words`, `same`, `different_once`, `different`, `they_say_different`, `ended`, `rest` or `unavailable`; a host
shows an unknown one like `ended`: title, text and actions. The page goes on by itself from `rest` and `unavailable`
once comparing is possible again. `words` has three entries in state `words`, else none: `name`
large, `emoji` beside it, in the order given. Each side gets them in its own language. `compare_answer` takes `same` from
the action, and the view's `round`. The host never puts the words into a notification, a log or a chat.

**The contact page.** `verification` gains `scan` (offer "Scan QR code"), `compare` (offer "Compare"; `waiting` true: the
friend is on the page now), `checked_at` (milliseconds, null: not checked or from before times were kept), `question` and
`warning`. `label` says when it was ("Checked today at 14:32"). Where `compare` is true the 40 digits and
`mark_verified` are gone (`comparison_code` and `action` null); where it is false, they stay, for a friend whose app
doesn't know it. `warning` true, which clients without the capability get too: `body` is a warning and is drawn as one;
it stays until a comparison succeeds or the friend's key changes. A new key takes the mark away.

A conversation carries `compare_waiting` while the friend is on the page and the person isn't: a line above the
composer with `text`, whose action `compare` opens the page.

### `profile`

The page behind Add by ID: the name field, the picture (the animal set and **Use your own picture…**), the
Friends ID with Copy, its reservation state written for the person (`id.note`, `null` while unreserved: nothing
needs saying until something happens to the ID), and the field to add someone by ID.
In an app of its own `id.state` is `setting_up` from a new profile's first start until a Friends host has confirmed
its ID, offline too: the host may give it another one. Views show `id.note` in place of the ID, and no Copy, no QR and
nothing else that hands the ID out. `friends_id` stays filled for clients that keep things by it, here and in the
footer; `links` is absent and `devices.add` `null` meanwhile. An ID from before this state existed never has it.
`picture.animal_set` and `picture.selected_index` tell the view which bundled set to offer and which animal is
selected; the view draws the set from its own copy. `id.qr_label` and `id.qr_payload` are `null` in M1, and views
show no QR and no QR button while they are: nothing on a Mac or a phone can open the code yet, so it would invite
a scan that does nothing. When a handler exists, `id.qr_payload` will be
`szfriends:add?id=<friends id>&key=<base64url identity key>`, and a scanned QR carries the key and is verified.
With the helper capability `links`, `links` lists the person's friend link and download links (§ Links); with
`devices`, `devices` lists the person's computers (§ Devices).

### `settings`

The Friends section of the host's Settings while Friends is on: name, ID, received files folder, automatic
acceptance summary and its per-friend switches, Delete history and Reset Friends with their confirmations. The
**Enable Shenzhen Friends** checkbox and the disclosure text belong to the host adapter, because they show while
Friends is off and no helper runs.

- `nearby`, when the helper adds it, says whether Nearby has the access and radios it needs (`note`) and carries the
  one button that fixes it when it has not: `activate` labelled Allow while nothing has asked for access yet (the
  system asks the first time), `open_settings` to the Privacy pane of the method that was refused, or to the Wi-Fi or
  Bluetooth settings while a radio is off, and `activate` labelled Try Again while a method is failing. `null` action
  when nothing needs doing. A view that does not know `nearby` shows nothing for it.
- `received`, with the helper capability `received.folder`, is the folder received files are saved to: `label` "Save
  received files to", `value` the folder's name ("Downloads" until the person chooses another), `path` the folder,
  `action` Show in Finder (`show_file` with that path), and `change` labelled "Change…" with the client-side action
  `choose_received_folder`: the view shows the platform's folder picker (folders only, New Folder allowed) starting at
  `path`, and sends `set_received_folder` with the folder chosen; nothing when the person cancels. `note` is `""` on a
  computer and views hide an empty note. When the last file could not be saved in this folder and went elsewhere,
  `note` says so ("The last file couldn’t be saved here, so it went to Downloads.", or "…so ShenzhenPDF kept it. Open
  it from its chat." when no folder took it) until a file is saved in the folder again or the folder is changed; the
  helper remembers this across restarts (`received-fallback` beside `received-folder`). On phones the folder cannot be changed: `path`, `action` and `change` are
  `null` (iOS `value` "Shenzhen 3D", `note` "In the Files app, under On My iPhone."; Android `value` "Downloads").
  A helper without `received.folder` sends only `label`, `note` and `action`, and views then show no value and no
  Change….

- `join`, with the helper capability `devices`, offers using the person's existing profile here (§ Joining, Offering
  it): `label` the row's heading, `note` what it does, `action` the button. Absent while this computer shares its
  profile with another one, or was removed from it.

**The folder received files go to.** Every file the helper publishes as received (a friend's file, a download link's
file, a copy from another of the person's computers) goes to that folder. Until the person chooses one it is the
system's Downloads folder (helpers under test: `SZFRIENDS_DOWNLOADS_DIR`, else `Downloads` inside their overridden
state directory). The choice belongs to this computer and is never synced. A file never replaces another: a clash
publishes "Name (2).ext", "Name (3).ext"… When the folder is missing, not a folder or cannot be written when a file
arrives, the file goes to Downloads, and failing that to the helper's own `received/` folder, so it is never lost.
Files already received stay where they were saved.

`set_received_folder` `path`: an absolute path, else `invalid_field` (field `path`); `file_missing` (`details.path`)
when it does not exist or cannot be read; `not_allowed` when it is not a folder, cannot be written, or is inside the
helper's state directory. The helper stores the folder's real path; a path that is Downloads clears the choice. The
result is empty, and the next `settings` snapshot shows the folder.

### `received`

With the helper capability `received.folder`: the files this computer received, for a host that keeps its own list
of them (ShenzhenPDF's Collection, recent files). `data.files[]`, newest first and at most 100, holds incoming files
in state `received` whose published file still exists: the `transfer_id`, the `path` it was published at, its
`file_name` (that path's last component), `received_at` (Unix seconds when it was published) and `source`: `friend`
for a friend's file, `link` for a download link's, `device` for a copy from another of the person's computers. The
helper sends a new snapshot whenever a file is published. A host remembers the `transfer_id`s it has handled, so it
adds each file once.

### `message_status`

Where a few of this person's outgoing messages stand, for a host surface outside Friends: ShenzhenPDF's AI chat keeps
a card for each message the person sent from it, which says "Sent to Mei" once Friends reports it delivered. Hosts
subscribe only when the welcome lists the helper capability `messages.status`. `params.message_ids` names 1 to 16
messages by the `message_id` `send_message` returned (more, none, or anything but strings fail with
`invalid_field`). `data.messages[]` holds, in that order, those that are this person's outgoing messages with a
delivery status, each with its `message_id` and the same `status` its conversation item carries, `cancelled`
included. An id that names anything else (a message the friend sent, a file, a message whose history was deleted,
nothing) has no row rather than failing, so subscribing again after a reconnect always works. Unlike
`open_conversation`, it marks nothing read and does not count as the conversation being on screen: following a send
from AI chat must not mark the friend's replies read before the person has looked at them.

### `join`

The new computer's side of joining a person's existing profile, with the helper capability `devices`: § Joining.

## Shared objects

- **Avatar.** `kind` `animal` (`set`, `index` into the bundled animal set), `image` (`path` to the helper's
  re-encoded photo, named by its content hash) or `placeholder`. Every avatar carries `initials` and `color`
  (`#rrggbb`, sRGB, readable under white initials) so a view can draw a placeholder when it lacks the animal
  (an index newer than its set) or the image file. For an animal, `color` is that animal's circle color from
  the set's manifest, so the placeholder resembles it; otherwise it is a stable palette color for the person.
  The helper writes each photo as a 256 px JPEG of at most 48 KiB, directly inside `pictures/` in its state
  directory. A view reads an `image` `path` only when it names a file directly inside that `pictures/` (no
  subfolder, no `.` or `..`, no doubled slash), judged by the path alone; `pictures/` is the helper's own
  directory, found as the state directory is, and only the photo itself is opened without following a link. The
  view opens it with `O_NOFOLLOW | O_NONBLOCK`, reads it only if it is a regular file of at most 256 KiB, decodes
  it only if it is a JPEG or PNG declaring 1 to 1024 px a side and decoding to exactly that size, and does all of
  this off the main thread, drawing the placeholder meanwhile and whenever the file fails a check. A damaged or
  planted entry in the helper's state (a link, a FIFO, a huge image) so never makes a view follow it elsewhere,
  block, or decode something enormous while the dropdown opens.
- **Route.** `kind` `local`, `online` (M2), `connecting` (M2), `offline` or `none`; `method` `lan`, `p2p_wifi`,
  `bluetooth`, `internet`, `relay` or `null`; `label` for the tooltip, `null` for `none`. Views draw one icon per
  `method` (waves for `lan`, two laptops under an arching wave for `p2p_wifi`, the Bluetooth rune, a globe for
  `internet`, a server for `relay`), by `kind` when `method` is `null` or unknown to them (`local` the waves, `online`
  the globe), the globe in the offline colour for `connecting`, a hollow dot crossed out for `offline` and nothing for
  `none` or a kind they do not know, with `label` as its tooltip; both views draw the same shapes.
- **Route, carried and VPN** ([ADR 0027](docs/adr/0027-route-planner.md) § 4). Optional keys that older
  views ignore, sent only on a live route (`local` or `online`):
  - `carried`: the methods the session and its lanes are up on now (the route planner's, rule 7), the session's
    first, then its lanes' (§ Fast transfers, Lanes), each once (`["internet", "bluetooth"]`), and any method in
    `moving` after them; absent or empty when nothing says. Views draw one icon per method, in that order, on the
    right of a friend's row, of the You row and of a row of Your computers, then the found methods (§ Views, `nearby`)
    not already shown, as before; in the conversation header (a friend's and You's) they stand after `subtitle`, on
    its right. Without `carried`, views draw the route's one icon, in the header also after `subtitle`.
  - `moving`: the methods that moved file bytes (PART and CHUNK data, either way) with the person or device in the
    last 1.5 s, as the helper's route meter counts them (`service/transfer/SZFriendsRouteMeter.m`,
    `szfriends-core/src/transfer/meter.rs`), in the order `lan`, `p2p_wifi`, `internet`, `bluetooth`, `relay`;
    absent while nothing moves. **One rule on every view: an icon is drawn in its route's colour (the colours of
    § Fast transfers, Progress by route: the network green, direct Wi-Fi teal, Internet purple, Bluetooth amber, the
    relay blue) only while its method is in `moving`; every other route icon (connected, seen nearby, found) is drawn
    in the secondary text colour, and a route that is not up in the offline colour.** Connected is not moving: with
    no transfer every icon is grey. Helpers republish when the set changes, so an icon turns grey within 2 s of the
    last bytes.
  - `moving_label`: with `moving`, what moves in words, the icons' tooltip then instead of `label`: "Sending over
    Bluetooth", "Receiving on your network and over Bluetooth", "Sending and receiving over the Internet"; the You
    route names each computer ("Mac mini · Sending over Bluetooth", one per line). Rows and headers read it aloud after
    the route's words ("nearby, over Bluetooth, sending over Bluetooth").
  - `vpn`: `null`, or `{"ours": bool, "theirs": bool}` when an Internet or relay route in `carried` goes through this
    device's VPN (`ours`) or the other side's (`theirs`). Views draw a small filled shield at the lower right of that
    route's icon, knocked out of the icon so it reads over the globe, in the icon's colour (grey unless that route is
    `moving`), when either is true; the route's `label`, which
    is the icon's tooltip and is read aloud with the row and header, already says it: "Online, direct, through your
    VPN", "Online, direct, through Mei’s VPN", "Online, direct, through your VPN and Mei’s", "Online, through the
    Friends relay and your VPN"; and with lanes or ways nearby too, "Online, direct, through your VPN, and nearby over
    Bluetooth". The person's own computers and phones say "this computer’s VPN" (a phone, "this device’s VPN") and
    "its VPN", the row naming the device: "Online, direct, through its VPN".
  - `live_routes`: every route a link is up on now with the person or device, each once, in the route order (`lan`,
    `p2p_wifi`, `internet`, `bluetooth`, `relay`): the session carrying it, the lanes beside it, and the sessions
    standing by with the person's other devices and their lanes (the You route: with any of the person's computers).
    Each is `{"method": …, "state": "carrying"|"idle"}`, `carrying` while file bytes or their acknowledgements
    (PART, CHUNK, HAVE, PROGRESS, either way) crossed it in the last 2 s. A dial still running, a lane being opened
    and a session not yet established are never listed, so attempts change nothing drawn; nor is a link beside the
    first one until it has stayed up 3 s or carries, so a dial the other side closes at once changes nothing either. Views that read it draw
    one icon per entry, in that order, where `carried`'s icons stood, in the route's colour while `carrying` and in
    the secondary text colour while `idle`, with no animation; the VPN shield as for `carried`. Views that do not
    read it go on drawing `carried` and `moving`, which stay as they were. The route's `label` names these ways too
    ("Nearby, on your network and over Bluetooth, and online, direct").
- **Route order.** Helpers dial and keep routes in one order: `lan`, `p2p_wifi`, `internet`, `bluetooth`, `relay`.
  Direct Wi-Fi (`p2p_wifi`, and the Wi-Fi Direct boost of § Fast transfers) follows the owner's rule
  ([ADR 0022](docs/adr/0022-direct-wifi-only-off-wifi.md)): only when **neither** device is on a Wi-Fi network, or the
  one that is is a phone running Shenzhen 3D that stays online over mobile data. Staying on the Wi-Fi network beside
  the direct link does not count: that shares the radio, which slows the network it sits beside. Each side says how it
  is in its handshake (capability bit 6, read afresh for every session and lane) and in BOOST's Abilities (bit 4); a
  session or lane on `p2p_wifi` closes as soon as it is up unless both handshakes set the bit, and a side that never
  sets it (a Friends protocol 1 helper, § Friends protocol 1 and 2) never gets direct Wi-Fi. A Mac wakes AWDL exactly while it is on no Wi-Fi
  network. Direct Wi-Fi is never added beside a LAN for speed. Anywhere else, or when unsure, it is skipped and the
  next route carries the session; friends' files and a profile's own devices alike. No device leaves its network
  silently: a phone that would leave its Wi-Fi for a boost asks first and rejoins it by itself afterwards. The relay is the last resort
  ([ADR 0020](docs/adr/0020-relay-last-resort.md)): it carries a file only when no other route works; while it does,
  helpers keep trying every other route at most a second apart, and one that appears carries the file at once,
  `progress` going on from where it was; while another route works the relay carries nothing. Views need no change.
- **Route, online (M2).** Only a helper that announces `online` says anything about the Internet; an M1 helper's
  words say nearby, whatever happens. With `online`:
  - a session over the Internet is kind `online`, never `local`: method `internet` reads "Online, direct", `relay`
    "Online, through the Friends relay" (the last resort, capped at 5 Mbit/s);
  - while no session is up and an attempt to reach the friend runs (direct, then the relay), kind `connecting` with
    method `null` reads "Connecting to Mei…", but only within 45 s after something new was queued for them or their
    conversation was opened (an offer still unanswered after that does not keep it up); a nearby session that is up
    keeps its own route meanwhile;
  - when the friend answered but every way failed, the relay included, kind `offline` reads "Couldn’t connect just
    now", the composer's `note` says "Couldn’t connect to Mei just now. Friends keeps trying, and sends what’s
    waiting as soon as it can.", and things waiting to go keep their status; it stays through the retries that follow,
    so the words do not change with each one, until a session opens, something new is queued for them, their
    conversation is opened or the network changes;
  - while no session is up and nobody tried to reach the friend yet (since the helper started, or since their last
    session ended), nothing is known, so nothing is said: kind `none` with `label` `null`, in the list, the header
    (whose `subtitle` is `null` too) and Details alike. Friends are only tried when something waits for them or their
    conversation is open, never all of them at the start. Without a connection of the person's own, a friend to reach
    counts as tried after about half a minute. People who are never tried (removed, or with a new key to
    review) have no line either;
  - once a try failed and until a session opens, kind `offline` reads "Not connected right now". In both cases waiting
    words say "online or nearby" ("Sends when Mei is online or nearby", the composer's note and `queued_note`);
  - while kind is `connecting`, a queued message's `status` is `connecting` ("Connecting to Mei…") and a queued file's
    `status_label` says the same; both keep Cancel;
  - a transfer through the relay carries `route_note` with an estimate that never assumes more than the relay's cap,
    and assumes 4 Mbit/s until a rate is measured ("Through the Friends relay, about 3 min").
- **Action.** A button: `action` names the intent to send with the object's id (`accept_offer` with the item's
  `transfer_id`, `block` with the view's `conversation_id`, `dismiss_banner` with the banner's `kind`,
  `cancel_message` with a message item's `item_id` as `message_id`, `fetch_from_device` and `fetch_from_friend`
  with the item's `transfer_id`, `add_from_mention` with the action's own `friends_id`, `identity_key` and `name`, and likewise
  `revoke_device` with its `device_id`, `approve_join` and `deny_join` with its `join_id`, `join_profile` with its
  `friends_id`) or a client-side action (`open_file`,
  `show_file` and `locate_file` with `path`; `open_settings` with `settings_target`; `choose_received_folder`, § Views, `settings`;
  `open_join`, which shows the `join` view, § Joining). `label` and `style` (`primary`, `secondary`,
  `link`, `destructive`) are display-ready; `note` is an optional explanation shown under the button. When
  `confirm` is present the view asks with that dialog first and sends the intent only on its confirm button;
  `reset_friends` is then sent with `confirm` `"reset"`, and nothing else of the action: a `then` on it
  (`open_join`) is for the view alone, which runs that client-side action once the reset succeeded and the views are
  subscribed again (the helper restarts its subscriptions after a reset). `confirm.destructive` draws the confirm button in the
  destructive color. `confirm.option`, when present, is a checkbox under the body labelled `option.label`,
  unticked each time the dialog opens; when it is ticked the intent also carries `option.field` set to `true`
  (Remove's "Also delete chat history" sends `delete_history: true`). When `arm` is present the button behaves like a row button with
  `arm` (§ Views, `list`): the first click shows `arm.label` in the destructive color and sends nothing, a second
  click within `arm.seconds` sends. Block always carries `arm`; Remove friend, Delete history (a friend's details
  and Settings) and Reset Friends carry `confirm`.
- **Friends IDs in text.** Display strings (`title`, `id_label`, banners, notes, messages in replies) join an ID's
  words with U+2011, a hyphen that never breaks a line, so a two-word ID is never split into what reads as two
  things. Fields named `friends_id` carry the ASCII form for Copy and intents. Anything that reads an ID a person
  typed or pasted (`add_by_id`, `set_filter`) treats U+2011 as `-`.
- **Rich text.** An array of segments: `text`, with optional `url` (a link the person can open; Friends never
  fetches link previews), `emphasis`, `match` (search) and `mention` (§ Mentions). Views concatenate segments in
  order.
- **Back.** `badge_count`, `badge_label` and `accessibility_label` for the back arrow.

## Mentions

`@` in a friend's composer names one of the person's friends inside the message. Whoever reads the message sees each
mention resolved against their own Friends list, so a sender cannot make a stranger look like a friend. The mentioned
person is not told; the conversation stays between its two people. The decision and its alternatives are ADR 0007.

**On the wire.** A mention is part of the message text, a Markdown link with Friends' own scheme:

```text
[@Mei Lin](szfriends:mention?id=jasmine-street&key=C7p4jaaHK1zWWJGVH-YasjrlEk8qfJvd3KLmn0IFY3E)
```

The link text is `@` and the name the sender sees for that person (their name, or else their Friends ID with U+2011
between its words), at most 64 characters (Unicode scalar values) on one line, with exactly these backslash-escaped:
`` \ ` * _ [ ] < > ! & ~ | $ ^ = ``. The destination carries the Friends ID, two or three words of the list, and the
identity key, 32 bytes in base64url without padding (43 characters, its one canonical spelling). Only that exact form is
a mention, so the store, search and the session frame keep one plain string.

**Composing.** Views never write IDs or keys. `send_message` carries `mentions`, one object per `@` chip in order, each
naming a friend by `conversation_id`, and its `text` holds U+FFFC (OBJECT REPLACEMENT CHARACTER, which AppKit and GTK
text views already put where an inline chip sits) once per mention, in the same order. The helper writes the n-th
friend's mention in place of the n-th U+FFFC, after turning any Friends link the person typed into plain text, so the
only mentions a message carries are the ones its helper wrote.

- The number of U+FFFC must equal the number of mentions, at most 20; otherwise `invalid_field` with `details.field`
  `mentions`. Without `mentions`, U+FFFC in `text` stays as typed.
- Each must name a friend with a Friends ID: `not_found` for an unknown `conversation_id`, `not_allowed` for anyone
  else, each with `details.field` `mentions[n]`. Rows with `mentionable` true are exactly these people.
- The 32,768-byte text limit applies to the text the helper writes.

**Arriving.** The receiving helper checks every mention before it stores the message: an ID whose words are in the
list, a 32-byte key in its canonical spelling, a name of at most 64 characters on one line, at most 20 mentions.
Anything else that links to `szfriends:` (a malformed or 21st mention, another Friends link, an autolink, a reference
definition, a wikilink, an inline HTML tag such as an anchor, however its attribute values are quoted), with the scheme
spelled any way a renderer reads it (a backslash before `:`, character references such as `&#58;`), is stored as the
plain text it showed, so it never reaches a view as a link.

**Resolving.** Snapshots show each mention for the person reading it:

| The mention's key is | Shows (`kind`) | A click |
|---|---|---|
| a friend's | `@` and the reader's own name for that friend (`friend`) | opens their conversation: `conversation_id` |
| the reader's own | `@` and the reader's own name, highlighted (`you`) | nothing |
| anyone else's | `@` and the name the sender wrote, never the ID (`stranger`) | opens `card` |
| anyone else's, under a friend's or the reader's own ID | plain text, not a link (forged) | — |

A stranger's `card` shows the name, "Friends ID brave‑otter", and what the reader can do from there: **Add** for
someone with nothing between them, or someone removed (`add_from_mention` with the action's own `friends_id`,
`identity_key` and `name`); "Request sent" while a request of the reader's waits; Accept, Decline and Block (with the
card's `conversation_id`; Block armed) when they asked the reader; "Blocked", and nothing to press, for someone the
reader blocked; and, again with nothing to press, that the link no longer matches when the Friends host vouched that
the ID now belongs to another key. Its `tooltip` says the same in a few words before the click.

In a message item, `text` carries each mention that shows as a link as `[@Label](szfriends:mention?ref=n)`, and each
other one as the literal text `@Name`. `mentions[n]` describes the link whose destination is `mentions[n].url`, and
the segment holding its label carries `mention` `n`. Views match a click by comparing the link's destination with
`url`, never by parsing it, and open no other `szfriends:` link. A mention inside a code span or block shows there as
its link's source, which names nobody's ID or key.

**Clients without mentions.** A client that did not declare `mentions` gets every mention as literal text with the
same resolved name, and no `mentions`, segment `mention`, row `mentionable` or composer `mention_note`.

**Elsewhere.** List previews and search excerpts show each mention as `@Name`, resolved the same way. Search reads each
mention as the name its sender wrote, never its ID, key or scheme, so nothing is found through them and every result
has a match the excerpt can show; a friend the reader calls by another name is found by the sender's name for them.

**Adding from a mention.** `add_from_mention` sends a friend request exactly as `add_by_id` does, nearby and (with
`online`) online, bound to the key in the mention: only that identity key may answer it, and any other answer is
refused before a session starts, whoever holds the ID. The request's row is named with the mention's name until the
person's own profile arrives, and their answer then waits for acceptance like any answer to Add by ID. When the
person's own data already gives the ID to another key (one of their friends holds it, or the Friends host vouched for
someone else), nothing is sent and the reply is `mention_mismatch`, whose message says the link no longer matches that
person. A mention of the person themselves answers `id_is_yours`; of a friend, `already_friends`; of someone blocked,
`blocked`; of someone whose request waits for the person's answer, `stale` (the card offers Accept instead); asking
again while a request is waiting answers as the first time did.

## Thumbnails

Every file offer shows a preview before it is accepted, for any format the sender's Mac can preview: the first page
of a PDF or document, the picture itself, a frame of a video (brief § Transfers, Thumbnails before acceptance).

- **What views get.** A transfer item's `thumbnail` holds `path`, a PNG the helper wrote into its own cache; `width`
  and `height` in pixels, at most 192 on the longer side, so a view can lay the item out before loading it; and
  `source`: `sender` for the picture the sender's Mac made, `local` for one made on this Mac from the file itself.
  Views load only `path`, never decode anything a friend sent, and treat a file they cannot read as no preview.
  Both apps draw a preview at the same size: at most 64 points on its longer side and never more than one point per
  pixel, so a small picture is not enlarged and a 192-pixel one stays sharp at 2x and 3x. A view loads `path` only
  when it lies directly in `thumbnails/` in the helper's state directory, and only as a regular file (no link
  followed) holding a PNG of exactly `width` by `height`; anything else shows the type icon, as no preview does.
- **Where it comes from.** The sender's helper renders each attachment with the system thumbnailer (QuickLook on
  macOS), off its own queue, within 2 seconds, without delaying the offer: no picture by then means none. It encodes
  the picture as QOI, at most 192 pixels on the longer side and 64,000 bytes, smaller sizes tried until it fits, and
  sends it in a THUMBNAIL session frame after the OFFER, behind queued messages, until the friend's Mac acknowledges it
  (`service/session/SZFriendsSession.h`; session minor 1, so a helper that predates it is never sent one). The sender
  shows the same picture on its own item, with `source` `local`.
- **What the recipient keeps.** At most one picture per offer from that friend, while the file has not arrived
  (waiting for an answer, or receiving). The declared size and the image header are checked before anything is
  allocated; the image is decoded by the helper's own bounds-checked decoder and written out as a PNG the helper
  encodes itself. A picture for an offer that is not waiting, a second one, or one that fails a check is refused and
  changes nothing.
- **After the file arrives.** The sender's picture is the sender's word for what the file looks like, not proof:
  once the file arrives and its digest checks, a picture made on this Mac from the real file replaces it (`source`
  `local`), or, when this Mac cannot preview the format, nothing does and the type icon shows.
- **When it goes.** Declining, cancelling, or an offer that fails before anyone accepted it deletes its picture on
  that Mac; Delete history and Reset Friends delete pictures with their transfers.

## Links

Friend links and download links ([friends-links.md](../docs/plans/friends-links.md)) reach an app from the link's
web page, whose buttons open `shenzhenpdf://friends/link#<payload>` or `shenzhenfiles://friends/link#<payload>`.
Everything here exists only while the welcome lists the helper capability `links`: without it hosts show no link
items, and `open_link` fails with `unknown_intent`, whose `message` the link page shows.

**The app's URL.** The host checks it before anything else and drops it, with nothing sent, unless all of this holds:
at most 512 bytes; its own scheme, host `friends`, path `/link`, no user, password, port or query, and a fragment
that is the whole payload. The payload is `f.` (a friend link) or `d.` (a download link) followed by unpadded
base64url (RFC 4648 § 5) that decodes canonically (no `=`, no length of 1 mod 4, unused trailing bits zero) to:

| Kind | Bytes |
|---|---|
| `d.` | version `0x01`, the link id (16), the link secret (32): exactly 49 bytes |
| `f.` | version `0x01`, the identity key (32), the invite token (16), the Friends ID's length (1, 3 to 64) and the ID (lowercase ASCII words joined by `-`), the name's length (1, 0 to 160) and the name (UTF-8, no control characters): nothing after it |

The page's own link is `https://<link origin>/f#<base64url>` or `/d#<base64url>`: the app payload is its path's letter,
a dot and its fragment. Hosts pass the payload as they received it in `open_link`, and the helper parses it again;
a host never acts on a link without the helper's card, and the card's buttons are the only way it acts.

**The card.** `open_link` answers with `card`: what the link is, written for the person, and its actions (`Add` for a
friend link, `Download` for a download link), each a § Shared objects action with the link's `payload` as its own
field, sent as it is. The views show it as the dropdown's link page (AppKit and GTK alike): `title`, `subtitle`,
`note` and the avatar, then the actions; a failed `open_link` shows its error's `message` there instead (a link that
expired, was revoked or was reset is `not_found`; a payload the helper cannot parse is `invalid_field`). The card
never shows anything the link's own bytes do not say, except what this Mac knows (that the person is already a
friend).

**Copying a download link.** Hosts offer Copy Download Link on one document (ShenzhenPDF: File ▸ Share, the tab's
menu and the drop panel's **Copy link instead**; Shenzhen Files: the file's context menu) with the expiry choice of
1, 7 or 30 days, 7 first. Their words are the host's own, because a host shows its menus while no helper runs. The
host sends `make_download_link` with the file object (§ Intents, Files: bound to the same immutable snapshot, an APFS
clone or the recorded size, date and SHA-256) and puts `url` on the pasteboard when the reply arrives, then shows
`message`, which says until when and on what condition the link works.

**Your links.** The profile's `links` (§ Schemas, `snapshot.profile`) is present while the helper announces `links`:
the friend link with Copy (client-side, `url`) and its `reset` action (`reset_friend_link`, with `confirm`, which
stops the old link working), then every live download link with its file's name, the downloads so far, when it
expires, and its `revoke` action (`revoke_link` with the action's own `link_id`).

**The helper** (`service/links/`, `SZFriendsLinks.h`). It announces `links` while it checks in with a Friends host,
whose web origin the links name: the signed list's `links` entry, else the main host's own. A download link holds its
file at once: an APFS clone in the state directory, or, where no clone can be made, the original's size, dates, inode
and SHA-256, served only while they still hold (the SHA-256 decides when only the change time moved). It sends
`link_register` for every live link on each host connection, `link_unregister` on Revoke, and forgets a link when it
expires (the clone goes with it). What it keeps of a link that ended is a tombstone for 31 days: the link id's hash
(`SZFriendsLinkTombstoneHash`, SHA-256 of `SZFriends link tombstone v1 ‖ id`) and why, revoked or expired, at most
500 (settings key `link_tombstones`); it sends them in `link_tombstones` when the link ends (on Revoke before
`link_unregister`) and on every host connection, and the host answers an open of such a link at once with
`link_ended` (HOST-PROTOCOL-ONLINE.md § Download links), so `/d` and `receive_link` say "revoked" or "expired" instead
of waiting. An open via a link id it does not hold gets no answer at all; a link it holds but
that expired gets `end` `expired` in reply to the hello; after the proof, a source that changed gets `end` `changed`
before any connection exists, and an `E` record `changed` instead of `F` if the bytes it read do not hash to the
link's SHA-256. The metadata JSON also carries `from`: `identity_key`, `friends_id`, `blake2b` (the file's BLAKE2b-256,
base64url) and `sig`, the sender's Ed25519 signature (domain `SZFriends link sender v1`) over the link id, the SHA-256,
the BLAKE2b, the size (8 bytes) and the file's name, the Friends ID and the sender's name, each length-prefixed (4
bytes, UTF-8). Pages ignore it. `receive_link` runs the page's exchange from the app's own helper, through its own host
connection (`sig_open` with `to.link_id`; the Rust helper opens a guest connection of its own, as the page does), with
the same attempts and timers; it needs `from` to verify, and files the
file as an accepted incoming transfer in that person's conversation (a row of their own if they have none, which offers
Add on their files until they are friends), checked against the BLAKE2b as any transfer is, then records the event
"Sent you Site photos.pdf through a link". It replies once the metadata arrived, or with `link_offline` when the
sender's Mac is not connected (it does not wait for it), `not_found` (revoked or expired), `link_changed` or
`link_failed`; a download whose connection drops mid-file carries on (below, Browser downloads) into the same
transfer, as a transfer resumes (ADR 0001), giving up only after 3 drops in a row that brought nothing new. A friend
link's `add_from_link` is `add_from_mention` for the link's key and ID, with the link's invite:
its REQUEST_BY_ID carries InviteProof (session field 32, HMAC-SHA-256 keyed with the invite token over
`SZFriends invite v1 ‖ h`), and the holder accepts a request whose proof matches a live invite at once ("Added through
your link"; the requester's history says "Added through Mei’s link"), at most 20 in any 24 hours through the standing
link (`SZFriendsInviteAcceptsPerDay`); past that the request waits for the person like any other. Requests by Friends
ID travel between Macs that are nearby and, once the helper reaches friends online, through the host as well
(`SZFriendsOnlineDriver.h`, Add by ID online: Noise NN carries REQUEST_BY_ID and RECEIVED, and no peer connection
exists until the holder's IK callback, which presents the request's token; a request from a mention or a friend link
admits only the key it carries, so that key's acceptance makes a friend at once, with no host attestation needed, while
any other Add by ID's acceptance without one becomes a request the person accepts). A request from a computer other
than its profile's first also carries that profile's chain (session field 33, CHAIN, when it fits the host's
4,096-byte setup payload): every computer of a profile listens online under the profile's first key, so the holder,
once the chain authorizes the computer that signed with the static key the request presents, files the person under the
chain's root and calls that computer back there; without it the callback went to a key nobody listens under. Older
helpers ignore the field. Reset revokes the standing invite
and makes a new one; one-time invites (30 days, used once) exist in the store, with no intent yet.

**The pages** (the host-pages area: `server/friends/src/pages/`, served by the Friends host at `/f` and `/d`). `/f`
reads its fragment as an `f.` payload and shows "Mei invited you to Shenzhen Friends" with **Open in ShenzhenPDF**,
**Open in Shenzhen Files** and **Open in Shenzhen 3D**, plain links to `<scheme>://friends/link#f.<fragment>` with the
schemes `shenzhenpdf`, `shenzhenfiles` and `shenzhen3d`; the app chosen last leads the next time (the browser's local
storage, key `szfriends-app`; no cookies). A browser cannot tell whether an app took the link, so 1.5 seconds after an
Open button the page says that app may not be on this Mac (or computer) yet, above a Get link for each app. On
Windows and Linux it offers **Open in Shenzhen 3D** alone, the only app with Friends there; elsewhere, phones included
(Shenzhen 3D's phone builds reach friends only nearby and open no links), it says where Friends works and shows no
Open button. `/d` reads a `d.` payload, connects as a guest at once and says "Waiting for the sender" until the sender
answers, then shows the file's name, size and thumbnail with **Download** and the same Open buttons. Both pages parse the payload as strictly as the helper, and say the link is incomplete
otherwise. Neither sends the fragment anywhere: `/d` gives the host only the link id. A `d.` payload is exactly 49 bytes
everywhere (the page, the helper and every app's URL check; `service/links/tests/download-payloads.json`) and carries no
name: the sender's name travels only inside the sealed metadata, so `/d` says "the sender" while it waits and
names the sender once the metadata arrives. Names and file names from the sender lose the invisible format characters
the helper strips (`SZFriendsIsStrippedCharacter`: U+061C, U+200B, U+200E–200F, U+202A–202E, U+2060, U+2066–2069,
U+FEFF, U+FFF9–FFFB) before the page shows them or offers the file's name to the browser, so `Invoice ` + U+202E +
`fdp.exe`, which would display as `Invoice exe.pdf`, shows and saves as the `.exe` it is.

**Browser downloads.** What `/d` and the sender's helper say to each other through the host (HOST-PROTOCOL-ONLINE.md
§ Download links). Integers are big-endian; `S` is the link secret, `id` the link id. Keys are HKDF-SHA-256 of `S`,
32 bytes:

| Key | Salt | Info | For |
|---|---|---|---|
| setup | `id` | `SZFriends link setup v1` | AES-256-GCM: setup payloads before the challenge |
| proof | `id` | `SZFriends link proof v1` | HMAC-SHA-256: the proof |
| session | `n_o ‖ n_s` | `SZFriends link session v1` | AES-256-GCM: setup payloads after the challenge |
| content(a) | `n_o ‖ n_s` | `SZFriends link content v1 ‖ a` | AES-256-GCM: records on attempt `a` (one byte) |

A setup payload (the `payload` of `link_open` and of each `sig_msg`, at most 4,096 bytes) is a random 12-byte nonce,
then AES-256-GCM of one JSON object with associated data `SZFriends link setup v1 ‖ sealer ‖ id`, the sealer one
byte: `O` (0x4F) the page, `S` (0x53) the sender. Whatever does not open, or opens to something unexpected, is
ignored without an answer. `n_o` and `n_s` are 16 random bytes each, base64url in the JSON.

| Step | From | Key | JSON |
|---|---|---|---|
| 1 | page, in `link_open` | setup | `{"t":"hello","v":1,"n":n_o}` |
| 2 | sender | setup | `{"t":"challenge","n":n_s,"o":n_o}`, or `{"t":"end","reason":…}` |
| 3 | page | session | `{"t":"proof","mac":…}`: HMAC(proof, `SZFriends link proof v1 ‖ id ‖ n_s ‖ n_o`) |
| 4 | page | session | `{"t":"offer","a":1,"relay":false,"sdp":…}` |
| 5 | page | session | `{"t":"cand","a":1,"c":[[candidate,mid],…]}`, finally `{"t":"cand","a":1,"end":true}` |
| 6 | sender | session | `{"t":"answer","a":1,"sdp":…}` and its own `cand` messages; `end` at any time |

- The sender stays silent to a hello that does not open, creates no peer connection until a proof verifies (compared
  in constant time), and closes the sid on a wrong one.
- `end` reasons are `revoked`, `expired`, `changed` (a source without a clone changed after linking) and
  `unavailable` (anything else, and any reason the page does not know). A sender that still remembers a revoked or
  expired link answers `end` rather than staying silent; for one it no longer holds, its tombstone makes the host
  answer `link_open` with `sig_opened` carrying `link_ended` (`revoked` or `expired`) and no sid, and the page says so
  at once. Only a link nobody ever ended this way leaves the page to say, after the host's 2 minutes, that the link
  isn't working.
- The page offers and creates the one data channel, `szf-link`, ordered and reliable. Attempt 1 uses only the STUN
  servers the page was served with. If its channel has not opened within 12 s, the page asks the host for
  `relay_credentials` and makes attempt 2 with `"relay":true` and relay candidates only; the sender drops attempt 1,
  takes its own relay credentials and opens a new peer connection with relay candidates only (the relay reaches only
  relays). Without a channel 25 s later the page gives up.
- Once the channel is open the page closes the sid, which ends its guest connection; the peer connection stays.

Records travel one per data-channel message, at most 65,536 bytes: a type byte, then AES-256-GCM under content(a)
with the nonce `type ‖ 00 00 00 ‖ index` (index 64 bits) and associated data `SZFriends link record v1`.

| Type | From | Index | Plaintext |
|---|---|---|---|
| `M` 0x4D | sender, when the channel opens | 0 | the JSON's length (4), the metadata JSON, a PNG or nothing |
| `C` 0x43 | sender | 0, 1, … | exactly 65,280 bytes of the file |
| `F` 0x46 | sender | the last chunk's | the rest, 0 to 65,280 bytes; an empty file is one empty `F` |
| `E` 0x45 | sender, instead of its next record | 0 | `{"reason":…}`, as for `end` |
| `Q` 0x51 | page | 0, 1, … (its own count) | `start`, `credit`, `cancel` or `done` (below) |

- The metadata JSON: `name` (1 to 255 characters), `size` (0 to 2^53 − 1), `sha256` (the file's, base64url), and
  optionally `type` and `sender` (the sender's name). The page's `Q` records are `{"t":"start","upto":64}` (with
  `"from":k` when a download carries on from chunk `k`, below),
  `{"t":"credit","upto":n}`, `{"t":"cancel"}` and `{"t":"done","ok":true}`. Chunk `i` starts at byte
  `i × 65,280`; a file has max(1, ⌈size / 65,280⌉) chunks.
- Chunks go only after `start`, and only while their index is below the latest `upto`. The page grants 64 ahead and
  moves `upto` every 16 chunks it has written, so a slow disk never fills its memory.
- The page hashes each chunk as it arrives and writes the `F` chunk only once the whole file's SHA-256 matches. A
  record that does not open, a short `C` or sizes that do not add up fail the download, and nothing partial is kept.
  `done` tells the sender a download completed, for its count.
- A download whose connection drops before `F` (the channel closes, the peer connection fails or stays disconnected
  8 s, or nothing arrives for 30 s while the sender has credit; the relay ends every session after an hour) carries
  on in the same page: it opens the link again from step 1 with a new `n_o`, so a new session and content key, checks
  that the new `M` names the same size and SHA-256, and sends `{"t":"start","from":k,"upto":k+64}` where `k` is the
  first chunk it has not written. Its hash and its sink carry over, so files of any size finish, through the relay
  too. The sender hashes bytes `0` to `k × 65,280` again before sending chunk `k`, so `F` still goes only for the file
  the link was made for; a `from` that is not a chunk of the file ends the channel. After 3 reconnections in a row
  that brought no new chunk the page gives up ("lost"), and nothing partial is kept. Try again starts afresh.

## Devices

One person's Friends on several computers ([friends-multi-device.md](../docs/plans/friends-multi-device.md); how the
helpers agree on who belongs is [ADR 0012](docs/adr/0012-device-chain.md), how they stay in sync
[ADR 0014](docs/adr/0014-sync.md)). Everything in this section and in § Joining exists only while the welcome lists
the helper capability `devices`: the fields marked so in § Schemas are absent without it, and the intents fail with
`unknown_intent`. The views' words say "computer", never anything about how computers belong to a profile; on a
phone (client capability `files.share`) the portable core says "device" where it means the one showing it ("This
device now uses your profile"), and where it means another one, "computer or phone". Every string is display-ready,
from the catalog (`service/presentation/SZFriendsCatalogDevices.m`, `SZFriendsCatalogJoin.m`).

**Your computers.** The profile's `devices` (`fixtures/snapshots/devices-profile.json`) lists every computer that
uses this profile, this one first, then the others by when they joined; removed ones are gone from it. `title` is the
section heading ("Your computers"), `add` says how to add one, and `rows` are `type.device_row`. `add`
(`type.device_add`) is `null` on a computer that was removed; otherwise its `title` ("Add a computer or phone") heads
three `steps`, in order, that name this profile's ID ("On the other computer or phone, open Friends and choose Use my
existing profile.", "Type this ID there: cottage‑violet", "Choose Approve when it appears here, then type the code
this computer shows."), and `friends_id` is that ID, ASCII, for a view that offers Copy beside the steps:

| Field of `type.device_row` | Type | What the view does with it |
|---|---|---|
| `device_id` | string | Opaque id (§ Framing), stable for the computer; sent back in `revoke_device` |
| `name` | string | The computer's name, as it named itself: "Sam’s Mac mini" |
| `system` | string | Its system: "macOS 26.1", "Linux"; a phone's says what it is, "Android phone", "iPhone or iPad" (as in the join rows' subtitles), and the heading is then "Your computers and phones" |
| `last_connected` | string | "This computer" on this computer's row; "Now" while connected; "5 min ago" within the hour; then the list's time words ("14:32", "Yesterday", "3 Oct"); "Not connected to this computer yet" for one this computer has never reached |
| `detail` | string | The line under the name: `system` and `last_connected` joined, "macOS 15.7 · Now" |
| `this_computer` | bool | The row of the computer showing it |
| `state` | enum | `connected` (this computer, or a session with it is live), `not_connected`, `never_connected`; views may draw a dot by it |
| `route` | route, optional | How another computer is connected now (§ Shared objects, Route): the live session's route, as a friend's conversation header shows it ("Nearby, on your network"), so views draw its icon and `label` with the row; kind `none` on this computer's row and on one not connected. Older helpers send none. It carries `carried` and `vpn` as a friend's does (§ Shared objects, Route, carried and VPN), drawn on the row's right |
| `accessibility_label` | string | The row read aloud: "Sam’s Mac mini, macOS 15.7, connected now" |
| `rename` | object or null | This computer's row only: a field (`label` "Rename", `placeholder`, `button_label`, `max_bytes` 64) that sends `rename_device` |
| `remove` | action or null | `revoke_device` with its `device_id` and `confirm`; null on this computer's row, which leaves the profile only through Reset Friends |

**Removing a computer.** The view asks with the action's `confirm` first and sends `revoke_device` with `device_id`
only on its confirm button. The confirmation says what happens: "Remove Sam’s Mac mini?", "Sam’s Mac mini stops
getting your messages and files. Your friends stop accepting messages from it as soon as one of your computers
connects to them. Chats already on it stay there. To use Friends on it again, start over there, then add it to your
profile again.", button "Remove". The reply comes once the removal is stored here, and the row is gone from the next
snapshot; the removal reaches the person's other computers and their friends the next time each connects. Errors:
`not_found` ("That computer was already removed.") for an unknown or already removed `device_id`, `not_allowed` for
this computer's own id or when this computer has itself been removed.

**Renaming this computer.** `rename_device` with `name`: 1 to 64 bytes of UTF-8 after trimming, no control
characters; the person's other computers show the new name once they connect. Errors: `name_invalid` ("Type a name
for this computer.", or "That name is too long or has a line break. Try a shorter one."), `not_allowed` when this
computer has been removed.

**This computer was removed.** When another of the person's computers removed this one, the list's `state` is
`device_removed` and `removed` (`type.device_removed`, `fixtures/snapshots/devices-list-removed.json`) says what
happened and what the person can do: "This computer was removed from your profile", "Another of your computers
removed it, so it no longer sends or receives messages. Your chats here stay readable. To use Friends here again,
start over, then choose Use my existing profile.", and its `action`, `reset_friends` with a `confirm` ("Start over on
this computer?"). The views show it above the rows, which stay and open their conversations for reading, and show no
Add by ID, no Nearby tab and no join rows; conversations come with the composer hidden (`visible` false), rows refuse
drops ("This computer can’t send anymore"). Intents that would send or change anything fail with `not_allowed`
("This computer was removed from your profile, so it can’t send anything."). Otherwise `state` is `normal` and
`removed` null. A computer removed while it was away learns it as soon as one of the person's other computers is
nearby (they look for it, and answer it only with the device chain that removed it) or the host turns its check-in
away.

**You.** A conversation with yourself (`conversation_id` `you`), whose messages and files reach every computer of the
profile (`fixtures/snapshots/devices-list.json`, `devices-conversation-you.json`). Its list row has `kind` `you` (every
other row `person`), the person's own avatar, title "You", the last item as its subtitle or "Send yourself messages and
files" while it is empty, a `route`, and `drop_label` "Send to all your computers". The row shows while the
profile has two or more computers, or once You holds anything. Its `route` is the worst route among the person's other
computers connected now, in the route order (§ Shared objects, Route order: a computer through the relay makes it the
relay, then Bluetooth, Internet, direct Wi-Fi, the network), drawn like a friend's, with that computer's `carried` and `vpn`; its `label`, the tooltip, names
each connected computer and its route, one per line in Your computers' order ("Sam’s Mac mini · Nearby, on your
network", "Raph’s iPhone · Online, through the Friends relay"), and `accessibility_label` ends with the same read
aloud. While none is connected the route is kind `offline`, the crossed-out icon, and its `label` says why: "No other
computers yet" while the profile has only this computer, otherwise "Your other computers aren’t connected right now"
(Your computers says when each last connected); `accessibility_label` ends with the same. Its conversation has header "You" with subtitle "On all
your computers", the list row's `route` (drawn after the subtitle; its `accessibility_label` "You, on all your
computers" ends with the route read aloud, as the row's does) and `details_available` false, no `request`, and a composer whose placeholder is "Message yourself" and
whose `note` is null unless something here has not reached every computer yet: "What you send here reaches your other
computers when ShenzhenPDF, Shenzhen Files or Shenzhen 3D is open on them." `send_message` and `send_files` to `you`
work as to a friend. A message's `status` is `queued` "Waiting for your other computers" until every computer has it,
then `delivered` "On all your computers"; a file is `queued` ("Shows on your other computers when they connect") until
every other computer lists it, then `delivered` ("Ready to download on your other computers", with Open and Show),
`sending` ("Copying to your other computers · 40%") while one of them downloads it, and `delivered` ("On all your
computers") once every one has it. A file still here but changed since it was sent (edited where it was sent from, or
the copy here edited) is here, with Open and Show, and `delivered` "Changed since you sent it": an edited file is
present whatever its size, and only the copy as sent, which the other computers' Download here needs, is gone. A file
whose copy as sent none of them holds anymore, here included (where it was sent from it moved off the disk, was
deleted along with its snapshot or changed on another computer, or the computer that had it left the profile), is
`missing` "None of your computers has the copy you sent", with no action: nothing can bring it back. A computer holds what it wrote itself, so a message
or file that came from there never waits for it. Every one of these words, the header's subtitle and the row's
`drop_label` and offline `label` included, names the other computer when there is one ("Here and on Raph’s POCO F7",
"Waiting for …", "Send to …", "… isn’t connected right now", "Shows on … when it connects", "Ready to download on …",
"Copying to … · 40%", "Not here · … doesn’t have the copy you sent", and the note "What you send here reaches … when … is open on it."); once
one of them is a phone or tablet they say "computers and phones", and on a phone "devices" ("On all your devices").
On the other computers a file in You is listed like any file another computer holds (§ Files another computer holds)
and copies only after Download here ([ADR 0023](docs/adr/0023-download-here.md)).

**Files another computer holds.** A file one of the person's other computers received or sent (in You or to a friend)
is in the history here at once, and waits on the computer that has it, whatever its size: nothing copies here by itself
([ADR 0023](docs/adr/0023-download-here.md)). Its transfer item has `state` `on_device`, `status_label` "On Raph’s Mac
mini" and the action `fetch_from_device` ("Download here", primary), sent with the item's `transfer_id`
(`fixtures/snapshots/devices-conversation-mei-files.json`). After Download here, `state` is `fetching`:
with `progress` and "Copying from Sam’s Mac mini · 25%" while it copies, together with `route`, the route of the
session it comes by (§ Shared objects Route; views draw it as the conversation header's, its icon and "Nearby, on
your network"), and through the relay a `route_note` with the time it takes ("Through the Friends relay, about 3 min"),
or `progress` null and "Copies when Studio
workstation is nearby with ShenzhenPDF, Shenzhen Files or Shenzhen 3D open" ("online or nearby" with the helper
capability `online`) while that computer is not connected; Cancel (`cancel_transfer`) stops it and the item returns to
`on_device`. Once here it is `received` with its `path`, as any received file. A computer that no longer has a
file's bytes (the person moved or deleted it there, or a file it sent is gone from where it was) stops counting as one
that holds it on every computer, so no computer offers Download here from it. Errors of `fetch_from_device`: `not_found`
("This file isn’t on your other computers anymore."), `not_allowed` when it is already here, `disk_full`. A file moved
or deleted here is fetched the same way (§ Getting a file again).

A computer not connected for 14 days may be erased or gone, so its files are not offered any more: the item says "On
Sam’s Mac mini, last connected 3 Dec" without an action, and a friend's file offers Get again from that friend. It
all comes back when that computer connects.

**Everything here with one tap.** `devices.files` (object or null, absent on older helpers) is there while files that
were never here are only on the other computers: draw `label` ("12 files (340 MB) are only on your other devices") and
the button of its `action`, `copy_from_devices` ("Copy all here"), under the rows. While they copy, newest first,
`copying` is true, the label counts what is left and the same button is "Stop": send `stop: true` as the action has it.
A Download here pressed meanwhile goes first. These copies stay in the app's own folder, not in the folder for received
files. Errors: `disk_full` when they do not all fit, `not_allowed` on a removed computer. `devices.only_here` (object or
null) counts the files no other computer has, for a person about to erase or give away this one: draw its `label`.

**What would be lost with a computer.** The body of `remove.confirm` begins with it: files that are only there, files
sent from it that friends have not downloaded yet, messages still arriving, or when it was last connected. Views that
draw only the body need no change. `remove.confirm.files` (object or null) has the files that are only there: `count`,
`size_bytes`, up to three `names`, `copying`, and `action`, `copy_from_devices` with that `device_id` ("Copy files
first"; null while they are copying): draw it as a further button, which sends the action and closes the question.

**Deleting history on several computers.** `delete_history` deletes on every computer of the profile (ADR 0014,
tombstones), so while the profile has two or more computers the words say so: Settings' `history.note` "Stored on all
your computers. Deleting it keeps your friends and the files you received.", its `confirm.body` "Your messages and
file history, with every friend and in You, are deleted from this computer, and from your other computers as soon as
they connect. …", and a friend's Delete chat history note "Clears this chat on all your computers. Mei stays your
friend." with a confirmation that begins the same way (`fixtures/snapshots/devices-settings.json`,
`devices-details-mei.json`). A profile on one computer keeps the one-computer words.

**Whether an own message has left this device** (clients that announce `chats.linked`). The `status` of an own message, and an
own file itself, has `sent: true` or `false`: false while it is only here, true once it lies on the relay, the linked app took
it, or it is delivered. Not in the chat with oneself, where nothing is sent to anybody. It says the same as `newest_state`.
An own file of a linked app's chat can have `state: "failed"` with `sent: true`: it was sent, only its original can't be had on
this device. Show it as sent, not as a message that didn't arrive.

**Calls as lines of the chat** (`calls.history`). Every call with a friend that has ended is an item with `kind: "event"`,
`event: "call"`, `text` as it is shown ("Voice call, 4 min", "Voice call, no answer", "Voice call, declined", "Missed voice
call", the same with "Video call"), `timestamp_ms`, and `call: {outgoing, state, missed, seconds, video}`. `state` is `talked`,
`no_answer` (one's own call; also when the other person declined, which they are not told), `declined` (on this side) or
`missed`. `seconds` is 0 unless they talked. One call is one line on all of the person's devices: answered or declined on one,
it is no missed call on another. It is never unread, is kept with the history and deleted with it, and brings a deleted chat
back. Calls from before this version, and calls in groups, have no line.

A call that reached none of the person's devices waits like a message, with the host too, and becomes a `missed` line with the
time of the call once one of them connects. There is one line and at most one notification for it, none if the call is more
than 7 days old. It goes only to devices whose version knows it; the caller sees nothing of it.
The notification has `kind: "message"` and, from library 66, `event: "missed_call"` beside it: an app that writes its own words
by the kind says "Missed call" there. Nothing in the chat becomes unread by it.

When a call that rang here is over because another of the person's devices took or declined it, `call_poll` with its `call_id`
answers `{"state":"idle","reason":"answered_elsewhere"}` or `"declined_elsewhere"`. Without `reason` the caller hung up, or
their version doesn't say. On the wire it is REASON (1 taken, 2 declined) in the CALL frame that ends it, which older versions
skip. From library 67 a decline needs no word from the caller: a device that still rings stops as soon as the `declined` line
of that call reaches it from the person's other device, with `"declined_elsewhere"` and no `missed` line.

From library 82, `call_poll` answers `"no_media": true` in a call between two people that was answered more than 4 seconds ago
while one of the two apps has so far given it neither sound nor `"video_ready": true`. It goes away for good once both have, and
says nothing about a silence later on. A person who has muted themselves does not cause it as long as their app sends
`video_ready`. An app sends `video_ready` from the first active poll on, also while the system has not handed it the sound yet; one
that can't show or send pictures sends it with empty `video_encoders` and `video_decoders`. Some released versions don't: a person
who uses one and is muted from the start causes the field too, although the call is fine. So an app that shows something for it
says that nothing has come from the other side yet, not that the call has failed, and never ends the call because of it.
The field is optional: without it a call works as before.

From library 85, a call between two people that runs survives a short loss of network when both devices have that version. While
nothing comes from the other side, or they say that nothing reaches them, `call_poll` answers `"interrupted": true` beside the
fields of the running call: an app shows that it reconnects, leaves the microphone and the pictures as they are, and keeps
polling. The field goes away by itself when the call goes on. Without a way for 30 seconds the call ends, and `call_poll` with
its `call_id` answers `{"state":"idle","reason":"connection_lost"}`. `call_end` works all the time; the other side hears of it as
soon as there is a way. An app that doesn't know the field shows a running call that is silent for a while. It is not
`reconnecting`, which belongs to group calls: some released apps end a call between two people when they read that.

An app whose sound didn't start ends the call with `call_end` and `"reason": "no_sound"`; the other side's `call_poll` then
answers `{"state":"idle","reason":"no_sound"}`. Only for a running call between two people with library 85 on both sides; any other
value is left out, and older versions see an ordinary end. On the wire it is REASON 4 in the END. Somebody who hangs up gives no
reason.

`call_end` with `"unanswered": true` ends the ringing of a call the person did not decline: the app gave up, or the system
silenced it. The line is `missed`, and nothing is announced. Their other devices ring on and hear of no decline. On the wire it
is REASON 3 in the END the device sends the caller. Before library 66 the field is ignored and the line says `declined`.

**A deleted chat leaves the list** (capability `chats.delete`). A friend and the chat with them are two things. After
`delete_history` the friend's row in `list` has `chat_deleted: true` until something happens between the two again; the
row stays, so a client can still offer the friend for a new chat, in a search or for a group, and leaves it out of its list
of chats. A group is named as in `react`, `group:<group_id>`, and offers it with `delete` in its `features`; its entry in
`groups` then has the same field. The person stays a member, messages the others do not have yet still reach them, and the
next message brings the chat back without the old ones. An open request and an invitation never have the field. The chat of
a linked app leaves `list` by itself and comes back the same way; the person's other devices follow for all three.

## Getting a file again

A received file the person moved or deleted can come back ([ADR 0016](docs/adr/0016-files-again.md);
`fixtures/snapshots/devices-conversation-mei-again.json`). Every string is display-ready, from the catalog
(`service/presentation/SZFriendsCatalogDevices.m`).

**Moved in Finder.** A received file the person moves on the same disk, or whose folder they move, is followed: the
helper keeps a bookmark of each received file (`received-bookmarks.plist` in the state directory, never synced), and
when the file is no longer where it was saved its row takes the path the bookmark finds. The item, Open, Show, the
`received` view and the person's other computers then use that path ("Saved to Archive"). The person's own files are
followed the same way: a copy of a You file from another of their computers, and the file one was sent from, so a
moved one stays here ("Here and on …") rather than turning into Download here. A file in the Trash, deleted
or on another disk is not followed and is moved or deleted below. A host shows a received file's card as one control:
a click on it opens the file, as its Open does, or, for a file the host does not read, opens it in the system's app
for it.

**Moved or deleted.** A file this computer received (or copied from another of the person's computers) whose
published file is no longer where it was saved (an edited file still there is here, whatever its size) has no
`file.path`, no Open or Show, and is shown by
where its bytes still are. The same holds for a file another computer received whose bytes no computer of the profile
holds anymore. In order:

1. Another of the person's computers holds it: `on_device`, "On Sam’s Mac mini" with Download here
   (`fetch_from_device`), exactly as a file that was never here (§ Devices). Download here copies it into the folder
   received files go to; as every file, it never copies by itself.
2. A friend sent it and none of the person's computers holds it: `state` `missing`, `status_label` "Moved or
   deleted", and the action `fetch_from_friend` ("Get again", primary), sent with the item's `transfer_id`, for a
   client with the capability `files.again` while that person is a friend. After Get again the item is `fetching`:
   "Copying from Mei Lin · 25%" with `progress` while it copies (and on a slow route `route_note`, as any file Mei
   sends), or `progress` null and "Copies when Mei Lin is nearby
   with ShenzhenPDF, Shenzhen Files or Shenzhen 3D open" ("online or nearby" with the helper capability `online`) while
   no session with them is live, with Cancel (`cancel_transfer`), which takes it back to `missing`. Once here it is
   `received` with its new `path`, saved where received files go. The friend's computer answers by itself, with no
   question to them: it already chose to send this file to this person. When it no longer has the file, or the file
   changed since it was sent, the item is `gone`: "Mei Lin doesn’t have this file anymore." with no actions.
3. Anything else (a file the person sent from another computer, a download link's file, a file in You, someone who
   is not a friend anymore): `missing`, "Moved or deleted", no actions.

The name in these words is the friend's display name, as the conversation's header shows it. `accessibility_label`
reads "Mei Lin sent Site photos.zip, ZIP archive, 48.2 MB, moved or deleted", and for `gone` "Mei Lin sent Site
photos.zip, ZIP archive, 48.2 MB. Mei Lin doesn’t have this file anymore."

**Errors of `fetch_from_friend`:** `not_found` ("This file isn’t in this chat anymore.") for an unknown transfer or one
whose history was deleted; `not_allowed` when the file is on this computer already, another computer of the profile
holds it (Download here applies), it is not a file a friend sent this person, that person is not a friend now, or this
computer was removed from the profile; `disk_full` when the file does not fit. A friend's helper without `files.again`
never answers: the item stays `fetching` with the waiting words.

## Stickers

With the capability `stickers` on both sides. The person's stickers belong to their profile and are the same on all their devices, up to
200 of them, 2,000,000 bytes each and 100,000,000 together. SZ Chat's own hosts only; any other gets `not_allowed`.

- `stickers {}` → `{revision, stickers: [{id, path, width, height, moving, size}], recent: [id], max}`, in the person's order. `path` is
  `null` while the picture is still on another device. Ask again when `stickers_revision` in the `list` view changes.
- `sticker_add {sticker_id, index?}` with the `sticker_id` of an item in a chat, or, with `stickers.file`, `sticker_add {path, index?}` with
  the absolute path of a WebP, GIF, PNG or JPEG on this device. The content decides, not the name. The picture is copied, so the file may
  go afterwards. It is kept unchanged: where a photo was taken and with what stays in it and goes to whoever gets the sticker, so a host
  gives a still picture only after making it anew. A sticker comes to the front, or to `index`; the same picture is never there twice, it moves. The result is that of
  `stickers` with `added`, the sticker's ID. `invalid_field` `path`: not an absolute path, no such file, no such picture, more than
  2,000,000 bytes or more than 8192 pixels on a side. `limit`: there is no room for another; its message is shown as it is.
- `sticker_remove {sticker_id}` and `sticker_place {sticker_id, index}` answer like `stickers`. After a removal `sticker_add` with its
  `sticker_id` and `index` brings it back until the helper starts again.
- `stickers_shown {sticker_ids}`: those on the screen now, up to 60, whose pictures come first. `[]` when the panel closes.
- `send_sticker {conversation_id, sticker_id, client_token}` → `{transfer_ids}`, in every kind of chat that takes pictures.

An item that is a sticker has `sticker: true` and, once its picture is here, `sticker_id` and `my_sticker`, whether it is among the
person's own. With `stickers.file` any other photo that is among them, byte for byte, has `sticker_id` and `my_sticker: true`; one that
isn't has neither, and is added by its `file.path`.

## Files of groups from several friends

A group's file the person asks for comes in parts from everybody connected who has it whole: the group's creator, and
those of the person's friends who are in the group. Members who are not friends are never connected with each other for
it. Nothing new is sent but one field and one ID; the parts are those of a pull (§ Fast transfers).

- **The tree.** The signed description of a file (`[2,"file",…]`) carries `root`: the root of its tree (ADR 0018, blocks
  as the size alone decides), base64url without padding. Earlier helpers read past it. A file without it comes from the
  creator alone. A friend who names another tree is left out and asked again after ten minutes at the earliest; every
  block is checked before it is written. Copies between the person's own computers go by the file's digest, whatever
  tree the author named.
- **The ID.** AGAIN's WANT BLOCKS names the first 16 bytes of SHA-256(`SZFriends group file copy v1\0` + group + file),
  in hex: the one under which the person's own computers copy the file, and one every member can work out.
- **Who gets it.** The asking friend must be in the group: by the creator's own record, or at a member by the list of
  members the creator sent. The message must still be there, and the giver must be in the group too. Everything else is
  answered NONE 0, as for a file nobody has. When the message is taken back, or the friend leaves or is removed, a file
  on its way stops with NONE 0.
- **Who gives.** The creator always. Others give to two people at a time, never during a call, on mobile data or on a
  network that costs, and on battery only above 40 %; a phone only on Wi-Fi, and what it does not say counts against it.
  Until then the answer is NONE 1.
- **Otherwise as before.** When nobody gives it within three seconds, or the creator's helper is an earlier one, the
  file is asked for whole from the creator. A creator who answers NONE 0 is asked for it that way at once, so that they
  get it from its author, while the others go on giving. An offer that arrives while a pull brings the file waits only
  while the creator takes part in that pull, or most of the file is here.

## Shared folders

A person shares chosen folders with a friend, read-only, and can take them back at any time
([ADR 0029](docs/adr/0029-shared-folders.md)). The friend browses them and copies files and folders from them, as
from a server. Helpers speak it only with helpers that set capability bit 12, so a friend on a released app is never
asked (`friend_unsupported`).

**Sharing.** `set_shared_folders` gives one friend their whole set at once: each entry of `folders` is either
`{"path": …}`, a folder of this device (an absolute path; `file_missing` when it is not a folder, `not_allowed`
inside the Friends state directory), or `{"name": …, "items": […]}`, a folder the app makes up from files and
folders anywhere on the device (absolute paths; SZ Files' "Unified Download"), which the app sends again whenever its
items change. At most 64 folders per friend, 100,000 items per list. An empty `folders` stops sharing with that
friend. The result lists the folders with their `folder_id`, which stays the same while a folder stays shared. What
is no longer shared stops at once: the friend's next request about it is `not_found`, and copies of it still queued
or moving are cancelled. Shared folders belong to this device: they never sync to the person's other devices.
`list_shared_folders` answers every friend's folders, with `path` for a folder and `items` (a count) for a list.

**Browsing.** `browse_shared` without `folder_id` answers the friend's shared folders (`folders`, possibly empty);
with one, `entries`: what that folder holds at `path` (`""` or absent for the folder itself, else `/`-separated
names from it, as `entries[].path` gives them): a folder's by name, a list's top level in the list's order (the
app's: Unified Download is newest first), at most 20,000. With `from` (0 for the first page) it answers one page
instead, as soon as the friend's device sends it: `entries` from that position and `next`, the `from` of the next
page, or `null` after the last; a listing asked page by page has no limit. The friend's device reads the listing when
asked for page 0 and serves the next pages from what it read for a minute. `stat_shared` answers one `entry`.
Each request goes to the friend's device and is answered when it answers: within 15 seconds, or `friend_offline`
(retryable) when no session with them came up or they did not answer. A path the friend's device does not serve is
`not_found`: anything outside the shared folder (`..`, a symbolic link leading out), and anything no longer shared.
Symbolic links are left out of listings and copies.

**Copying.** `copy_shared` copies a file, or a folder with everything in it, to `destination` (an absolute folder
of this device; the folder received files go to when absent). The friend's device offers each file as it would any
file, through the same routes and fast transfers, and this device takes them at once whatever automatic acceptance
says, keeping the folders below what was copied; a name already taken gets " (2)". The result says how many files and
bytes are coming (`copy_id`, `files`, `bytes`); they then show in the conversation as files received, on both sides,
so the person sharing sees what was copied. At most 10,000 files per copy (`too_many_files`: copy smaller folders).
Empty folders are not copied.

## Joining

A new computer joins its person's profile ([friends-multi-device.md](../docs/plans/friends-multi-device.md) §
Joining; [ADR 0013](docs/adr/0013-joining.md)): it asks by Friends ID, one of the person's computers approves and
shows an 8-digit code, and the code typed on the new computer proves to both that they reached each other. The
exchange between helpers is `service/identity/SZFriendsJoin.h`; this section is what the views see. Its fixtures are
`fixtures/snapshots/join-*.json`, `list-join-requests.json`, `badge-join-requests.json` and
`devices-list-new-computer.json`.

**Offering it.** Joining replaces this computer's own profile, so it is offered wherever someone setting up a new
computer or phone looks, and says what it costs. Settings' `join` (`fixtures/snapshots/devices-settings-join.json`,
`phone-settings-join.json`) and the list's `join` (`devices-list-new-computer.json`, `devices-list-join-reset.json`)
are present while this computer's profile is on this computer only and it was not removed; the list shows its `join`
while the name prompt shows, and while this computer has nobody in Friends, so a person who chose a name first still
sees it on the empty list. Each has a `note`, what it does ("Already use Friends on another computer or phone? Bring
your friends and chats from it here."), and an `action` labelled "Use my existing profile…":

- While this computer has nobody in Friends (no friend, request or history with anyone), there is nothing to lose:
  the action is the client-side `open_join`, and the view shows the `join` view at once.
- Otherwise the action is `reset_friends` with a `confirm` that says what goes ("Use your existing profile here?",
  "This computer’s own ID, cottage‑violet, and its friends and chats are deleted from this computer. Then you type
  your ID from your other computer or phone, approve there, and your friends and chats come here. Files you received
  stay where they were saved.", "Delete and Continue", destructive) and `then` `open_join`. The view sends
  `reset_friends` as from Settings' Reset Friends, never `then`; once the reply succeeds and its views are
  subscribed again, it shows the `join` view on the fresh profile.

A view outside the dropdown (Settings) closes itself or opens the dropdown to show the `join` view there.

**On the new computer: the `join` view.** `subscribe` with view `join` (no params).

| Field of `snapshot.join` | Type | What the view does with it |
|---|---|---|
| `state` | enum | `idle`, `waiting`, `checking`, `wrong_code`, `not_reached`, `denied`, `expired`, `too_many_attempts`, `joined`, or `unavailable` (this computer already has friends, so joining is not offered) |
| `title` | string | The heading |
| `message` | string or null | The line under it |
| `friends_id` | string or null | The ID asked for, ASCII, from `waiting` on |
| `id_field` | object or null | `idle`: a field with `placeholder` and a `button`, which sends `join_profile` with what was typed |
| `code_field` | object or null | `waiting` to `not_reached`: `length` (8), `placeholder`, `button` (sends `enter_join_code`) and `enabled` (false while `checking`) |
| `error` | string or null | Why the last code did not work: it did not match, or no computer of the profile answered |
| `actions` | array | § Shared objects actions: `cancel_join` (Cancel) while joining; `join_profile` with `friends_id` (Start again) and Cancel after Deny, an expired code or three wrong codes |
| `route` | object or null | § Shared objects Route, drawn as the conversation header's (the route icon and `label` beside it, "Nearby, on your network"): `checking`, the session carrying the code ("Online, through the Friends relay" through the host); `joined`, the best live session with another of the person's computers, while friends and chats come over. `null` otherwise, and whenever none is connected |

`join_profile` takes `friends_id` as `add_by_id` does (U+2011 read as `-`); errors `id_invalid`, `id_is_yours`, and
`not_allowed` when this computer already has friends or shares a profile. `enter_join_code` takes `code`, eight digits
with any spaces or dashes; `invalid_field` (field `code`) otherwise, `not_allowed` when no request is waiting.
`cancel_join` stops asking. Once `joined`, the computer has the profile's name, ID and picture; friends and chats
follow from the person's other computers.

**On the person's other computers: join rows.** The list carries `join_requests`, oldest first, above the rows, and
the badge counts each one (both ways of waiting count: for the person's Approve, and for the code to be typed):

| Field of `type.join_request` | Type | What the view does with it |
|---|---|---|
| `join_id` | string | Opaque; sent back in `approve_join` and `deny_join` |
| `state` | enum | `waiting` (Approve and Deny) or `approved` (the code shows) |
| `title` | string | "Sam’s MacBook Air wants to join your profile"; approved: "Type this code on Sam’s Mac mini" |
| `subtitle` | string | "macOS 26.1 · Approve only if you’re setting up that computer now"; approved: "macOS 15.7 · Waiting for the code" |
| `code` | string or null | Approved: the code in two groups, "4831 2207", drawn large and selectable |
| `code_accessibility_label` | string or null | The code digit by digit, "4 8 3 1, 2 2 0 7" |
| `code_note` | string or null | When the code stops working, and that it goes to nobody |
| `actions` | array | § Shared objects actions. Waiting: `approve_join` (primary) and `deny_join` with `arm`; approved: `deny_join` labelled Cancel |
| `accessibility_label` | string | The row read aloud |

A request is never approved by itself: only `approve_join` draws a code. `approve_join` and `deny_join` take
`join_id`; `not_found` once that request is gone (it expired, another of the person's computers added the computer,
or the new computer started again). `approve_join` on a row already approved succeeds and keeps the code it shows;
views disable Approve once pressed, until the snapshot shows the code. Deny is final for that request, and the same
computer's requests are turned away for 30 minutes. Cancel on an approved row withdraws the code the same way.

**Between the computers.** Nothing here is stored: a helper keeps requests and codes in memory, and a restart forgets
them (the new computer asks again).

- The request (keys, name, system, the ID typed, signed by the new computer's key) goes nearby over Noise NN as Add by
  ID does, to every device the new computer cannot recognise, and every device answers RECEIVED alike. Online it is
  the payload of an open to the Friends ID (`'J'`, 1, the request): the host hands it to each connected device of
  that profile, nobody answers, and it counts against the caller's join opens, 40 an hour as the host counts them,
  never against Add by ID's 5 opens by ID. Each repeat refreshes the row; the new computer repeats it once per
  presence window nearby and every 20 minutes online.
- A device shows at most 3 rows at once and 6 new rows an hour, one per requesting computer. At 3 rows the newest
  request takes the place of the waiting row repeated least recently (an approved row keeps its place), and taking a
  place is not a new row, so requests nobody wants never use up the hour; a row denied, or ended because another of
  the person's computers added that computer, gives its hour's slot back. A row ends 30
  minutes after the last copy of its request, as soon as the device chain carrying the new computer reaches this one,
  or with the profile (Reset Friends).
- Approve shows a fresh code for 5 minutes. Typing it starts one CPace run (draft-irtf-cfrg-cpace-13, ristretto255,
  SHA-512) per session from the new computer: nearby to every device again, online as an open carrying NN message 1
  (`'J'`, 2) that only a device holding an approval answers. The code is the password, the session's handshake hash
  the sid, and the request's keys are bound in, so whoever sits between the two computers learns nothing and gets
  one guess per run; each run costs one of three attempts, and the third failure ends the approval. A wrong code
  shows `wrong_code`; no answer within 10 s, `not_reached`.
- The approving computer then signs the add link, stores the chain, and sends the chain and the profile, in parts of
  900 bytes, on the same session. The new computer checks that the chain holds it and the computer that showed the
  code, then adopts both.
- On the wire: session frame JOIN (25) with one field, Join (34, 1 to 1,000 bytes), only in NN and in both directions
  (`service/session/SZFriendsSession.h`); online the same frames travel as Frame items, at most three to a payload.

```schema snapshot.join
data.state: enum(idle,waiting,checking,wrong_code,not_reached,denied,expired,too_many_attempts,joined,unavailable)
data.title: string
data.message: string|null
data.friends_id: string|null
data.id_field: @join_id_field|null
data.code_field: @join_code_field|null
data.error: string|null
data.actions: array
data.actions[]: @action
data.route: @route|null       # checking and joined only, while a session is live
```

```schema type.join_id_field
placeholder: string
button: string               # sends join_profile with the typed ID as friends_id
```

```schema type.join_code_field
length: integer              # 8
placeholder: string
button: string               # sends enter_join_code with the typed code
enabled: bool                # false while a code is being checked
```

```schema type.join_request
join_id: string
state: enum(waiting,approved)
title: string
subtitle: string
code: string|null
code_accessibility_label: string|null
code_note: string|null
actions: array
actions[]: @action
accessibility_label: string
```

```schema intent.join_profile
friends_id: string
```

```schema intent.enter_join_code
code: string
```

```schema intent.cancel_join
type: enum(cancel_join)
```

```schema intent.approve_join
join_id: string
```

```schema intent.deny_join
join_id: string
```

## Notifications

The person hears about a friend's message, file, request or acceptance, and about a computer asking to join their
profile, through the system's notifications ([ADR 0017](docs/adr/0017-notifications.md)). The helper capability
`notifications` says this helper posts them. One process per device posts: the helper on a computer, shared by every
app there, and the core inside the app on a phone. Views never post.

**What notifies.** A friend's message (title the friend's name as the list shows it, body the text, or "New message"
with previews off); a file a friend offers that waits for an answer ("Mei wants to send you Bracket.step"), or one
accepted automatically, once received ("Mei sent Bracket.step"); a friend request ("Wants to be friends"); this
person's request accepted ("Accepted your friend request"); someone added through this person's friend link, or
added by this person through theirs; a computer or phone asking to join the profile. Every word is from the catalog
(`notify.*`, `service/presentation/SZFriendsCatalogNotifications.m`).

**What never notifies.** The conversation a focused window shows (`set_focus`); anything the person did on another
of their devices; the You conversation; a friend's item that came by sync already read, or sent more than 10 minutes
before it arrived here; anything in the store before the helper started; blocked people; anything while Notifications
is off or the system refuses. Each item is decided once, when it is first committed to this device's store.

**Focus.** `set_focus` `conversation_id` (string or `null`): the conversation this client's focused window shows,
`null` when the window loses focus, the app goes to the background, the dropdown closes or shows another page.
Clients that declare `notifications.focus` send it on every change. The helper keeps one value per connection and
drops it on disconnect. A client without `notifications.focus` that holds an `open_conversation` counts as focused
on it.

It also says when a friend who is away is worth looking for more often: while the conversation it names is a friend's
with no connection, the helper offers one over the Internet about every 15 s, for ten minutes, then at its usual pace.
So `null` must also be sent when the screen is locked or dark. A conversation that is only open does not count here,
with or without `notifications.focus`.

**Where a click goes.** The app the person last used Friends from (the last client that sent `activate`,
`open_conversation` or a non-null `set_focus`), remembered across restarts; ShenzhenPDF on a Mac and Shenzhen 3D
elsewhere when there is none. The click opens `<client.url_scheme>://friends/conversation/<conversation_id>`, or
`<scheme>://friends` for a join request. Every host routes that URL to its Friends dropdown or panel, open on that
conversation, whether or not it was running.

**Reply.** Message notifications offer Reply where the system has inline replies (macOS, Android); the helper sends
the text in that conversation as `send_message` would and marks it read.

**The ask.** On macOS and iOS (clients that declare `notifications.ask`) the list's `banner` is kind
`notifications` while the system has not been asked, Notifications is on and the person has not chosen Not Now:
"Get a notification when friends send you a message or a file.", `action` `allow_notifications` (Turn On) and
`dismiss` `dismiss_banner` kind `notifications` (Not Now). Nothing is asked at launch. Android asks for
POST_NOTIFICATIONS in the same request as Bluetooth. Windows and Linux need no permission.

**Settings.** `settings.notifications`: `enabled` (Show notifications) and `preview` (Show message text) switches,
sent back with `set_notifications`; `note` and `action` for the permission (`allow_notifications` Allow, or
`open_settings` with `settings_target` `notifications`); on Android `background` ("Stay reachable in the
background", clients that declare `background.reachable`) with its battery note, and on Android phones
`mobile_data` ("Use mobile data", on by default): on, Friends carries over mobile data beside Wi-Fi too (one more lane
of a friend's group, over the phone's cellular network, direct only); off, nothing of Friends goes over mobile data,
and while it is the phone's only network the Internet and relay routes are blocked (`mobile_data_off`). All of it
belongs to this device and never syncs.

**Tests.** A helper in a test home (`SZFRIENDS_STATE_DIR`) never touches the system's notification service: it
appends each request, withdrawal, ask and routed click as JSON lines to `<state dir>/notifications.jsonl`, reads its
permission from `SZFRIENDS_NOTIFY_PERMISSION`, and accepts `test_notification_response`. Elsewhere that intent fails
with `unknown_intent`. ADR 0017 gives the request's fields.

## Fast transfers

Proposed in [ADR 0018](docs/adr/0018-fast-transfers.md) and not built yet: until a helper ships it, nothing here
appears. Between two devices whose helpers both have it, files move in checked blocks over several connections and
routes at once and resume from exactly what arrived; with anyone else, files move as they do today. Views need no
change for what follows: it adds no intent, view, field or capability, only these rules on fields that exist. Progress
by route adds fields to `progress` and a client capability; the Wi-Fi Direct boost (last item) adds two intents and a
client capability.

- **Progress.** A transfer's `progress` counts the bytes as they arrive, on both sides: the receiver the bytes it has,
  the sender those the receiver acknowledged (HAVE, pieces included), so a slow route moves the bar from the first
  second rather than once per checked block. Blocks are still checked whole; one that fails its check takes its bytes
  back, the only time `progress` goes down. Checked blocks keep their value through a route change, sleep or a restart
  of either computer: a transfer that stops and starts again carries on from where it was (less the bytes of blocks
  not yet checked when a computer restarted), and after a route change only what was on the way is sent again. Blocks
  may arrive out of order; `progress` is still a fraction of the file.
- **Several routes.** `route_note` keeps its rule (only when the file moves slowly enough that the time left helps
  the person decide) and names the routes that carry the file. When Bluetooth helps a slow network, "Over your network
  and Bluetooth, about 2 min" (catalog `estimate.network_and_bluetooth`, through `estimate.with_time`). When Bluetooth
  drops out, the words go back to the ones for the network alone and nothing else changes: the file does not pause.
- **Progress by route.** For a client with the capability `transfers.progress`, a transfer with `progress` (sending,
  receiving, Finishing, and copies from the person's other computers or from a friend again) also carries what draws
  it by route. Each helper counts the file bytes every session carries for it, by the session's route, and works out
  a smoothed speed and a time left that counts down steadily (`service/transfer/SZFriendsRouteMeter.m`,
  `szfriends-core/src/transfer/meter.rs`), at most as often as progress is published. `routes` lists, in the order
  same Wi-Fi (`lan`), direct Wi-Fi (`p2p_wifi`), Internet direct, Bluetooth, relay, every route that carried some of
  it, `active` while it carries the file now (a route another one replaced stops being active at once); views draw
  each as a small rounded square in the route's colour with a white glyph, an outline when not active, and its
  `label` ("Bluetooth · in use") as tooltip and accessibility label. `segments` split the bar (`fraction` of the
  whole file each, adding up to `fraction`) in the routes' colours. `amount_label` ("31.2 MB of 48 MB · 65 % · 12.4 MB/s", the
  percentage whole, after a no-break space; "22 MB · 100 %" while finishing) and `time_left_label` ("2 s left", null while unknown, "Finishing…") go under the
  bar, `detail_label` under them: "Via" and the routes in use joined by " + ", then the transfer's notes ("From 2 of
  your computers" when a copy comes from several of them at once, "From 2 devices at once" when a friend's is one; "you’ll rejoin “HomeWiFi” after" on the Wi-Fi
  Direct boost's direct leg). While `finishing` is true there are no routes and the bar is full and moves gently
  (still under reduce motion). Such a transfer has `route_note` null, unless the boost asks or says it is connecting,
  rejoining or did not get back, and no `route` (the detail line says it). Views show the status line's actions but
  not `status_label` while `amount_label` is set; `accessibility_label` still says everything.
- **How it went through.** For the same clients, a transfer that is no longer moving (`delivered`, `received`,
  `cancelled`, `failed`) carries `route_segments` when its helper kept what each route carried: the moving bar's last
  `segments`, in the same order and colours, each `fraction` of the whole file, adding up to 1 once the file was
  delivered or received, and to the share that had moved when it was cancelled or failed. Views draw it as a thin bar
  (about a third of the moving bar's height) where the moving bar was, with no text of its own: the card's
  `accessibility_label` and status line say what happened. A file that went over one route has one segment. Each
  helper adds up what its route meter counted for the transfer, over every run of the helper that moved it, when a
  run ends, and keeps it with the transfer (store schema v14, `transfers.route_bytes`), so it survives a restart;
  a transfer that ended before then, or that nothing was counted for (a copy from another of the person's computers),
  has none, and views draw no bar for it, never a guessed one. Older views ignore the field.
- **Finishing.** After the last block, the receiving helper checks the whole file before it is saved. When that takes
  more than a second (large files), the item stays `receiving` with `progress` 1 and `status_label` "Finishing…"
  (catalog `transfer.finishing`); its `accessibility_label` ends ", finishing". Then it is `received` as today.
- **Nothing to choose.** There is no setting for routes, connections or compression. A file that fails a check is
  fetched again block by block by the helpers; the person sees `failed` only when the file cannot be completed at all
  (the sender no longer has it, or it changed), with today's words and Try again.
- **An incoming file that didn’t arrive** (library 77). `state` is `failed` when the sender no longer sends it: with "This
  file didn’t arrive completely. Ask Ana to send it again." when the sender’s helper says that the file was lost, and "This
  file didn’t arrive." when it gives no reason (libraries up to 76). It is `cancelled` only when somebody cancelled it.
  Both sentences come ready in the item and its `accessibility_label`; a host shows them as they are and offers no action.
  Between helpers, CANCEL carries the optional tag REASON for this (1: lost, 2: cancelled), which earlier ones read past.
- **Getting a file again and copies from the person's own computers** (§ Getting a file again, § Devices) resume from
  the blocks they already have in the same way: "Copying from Mei Lin · 90%" carries on at 90 %.
- **Lanes for pulls** ([ADR 0025](docs/adr/0025-lanes-for-pulls.md); helpers only, nothing for views). When Download
  here or Get again moves under 4 MB/s, the pulling helper dials a lane on another route beside the session: Bluetooth
  to another of the person's devices, or a friend's lane by ADR 0018 § 6's rules (never the relay beside a direct
  route, one lane on Bluetooth or the relay, direct Wi-Fi only under ADR 0022). With an own device either side dials,
  Bluetooth only; the group is the sync session's (same Lane token, the lane authenticates as that device), lanes
  crossing on a one-lane route are both admitted, and the group ends with the sync session. Each lane is a holder of
  its own in the pull. WANT BLOCKS asked on a lane is served on it, and its BLOCKS FOLLOW or NONE, HASHES, PARTs and
  HAVEs stay on that lane; every other frame is handled as on the session. The side that dialled closes the lane after
  30 s unused. Progress by route shows the lane's route as any other (`routes`, `segments`). A pull hands out 256 KiB
  slices (ADR 0018 § 9.6): a holder whose handshake sets capability bit 9 is asked for a slice's pieces (WANT with
  Pieces) and told in a HAVE's Pieces what it need not send; one without bit 9 is asked for whole blocks as before.
- **Wi-Fi Direct boost** ([ADR 0019](docs/adr/0019-wifi-direct-boost.md), under the rule of
  [ADR 0022](docs/adr/0022-direct-wifi-only-off-wifi.md)). When the two devices met only over Bluetooth, are not on the
  same network, each is on no Wi-Fi network or is a phone on mobile data, and the file would take at least 20 s longer
  over Bluetooth, an Android phone can host a direct Wi-Fi link that the other device joins. A device that would leave
  its Wi-Fi network (only a phone on mobile data can) asks first, on the transfer, and only in views that declared
  `transfers.boost`: `route_note` is the question ("Go faster? Mei isn’t on your Wi-Fi, so this is going over Bluetooth
  (about 12 min). Leave your Wi-Fi for about 1 min to connect to Mei directly. Your phone stays online over mobile data
  and rejoins it by itself when it’s done.", catalog `transfer.boost.ask.mobile`; phones that ask again with a system
  prompt add "Then choose Join.") and `actions` start with Go faster
  (`boost_transfer`, primary) and Not now (`skip_boost`, secondary) before Cancel. Views show them as any action and
  note. Not now is final for that transfer. Afterwards `route_note` says what happens: "Connecting directly to Mei…",
  "Going directly over Wi-Fi. Your computer rejoins “HomeWiFi” when it’s done." (or, on a device that stays online another
  way, that it does), "Rejoining “HomeWiFi”…", and if it did not get back by itself "Your computer didn’t get back on
  “HomeWiFi” by itself. Choose it in the Wi-Fi menu." A device on no Wi-Fi network, or a phone that stays on its
  Wi-Fi beside the link, has nothing to leave and is never asked.

## Static strings

`welcome.strings` holds the labels that do not depend on state, keyed as below, so the catalog stays in the
helper and GTK and AppKit show the same words. Views show nothing rather than invent text when a key is absent.
Views fill in only these: in the four drag strings, `{count}` with the number of files (`drop_send_many`) or of
files after the first (`drop_send_file_and_more`) and `{name}` with the first file's name, using the named forms
when they know every file's name and the counted forms otherwise; in `link_elsewhere`, `{host}` with where a link
really goes (its host, or the address of an email link) and `{shown}` with the site the link's words show. The link
menu of a friend's message shows `link_elsewhere` only when the two differ, then the real address, then
`link_open`, or `link_open_email` for an email link. `queued_note` is for a host's own surfaces, such as the Send
card in ShenzhenPDF's AI chat, which fill `{first}` with the friend's name; the conversation's `composer.note`
carries the same sentence filled in. A helper that announces `online` says "online or nearby" in it instead.
`show_all` labels the control under a message a view shows as plain text and cuts short to keep the conversation
quick to open; pressing it shows the rest of that message. `drop_folders_refused` and `drop_not_a_file` are what a
target that takes files says while a folder, or a symbolic link or special file (FIFO, socket, device), is dragged
over it: the helper sends only regular files, so views refuse the others there. `save` labels the button beside the
field where the person types the name friends see (the list's `name_prompt` and the footer's rename); `name_empty` is
what that field says when Save or Return finds nothing typed, or only spaces, instead of sending `set_name`;
`name_saved` is what shows there once the helper has the name, with `{name}` filled in by the view.
`new_message` and `new_messages` label the pill over the bottom of a conversation scrolled up while the friend's
messages or files arrived below; views fill `{count}` in `new_messages` with how many (§ Views, conversation).
Friends is a beta: `beta` is the small tag beside the dropdown's title (`button_label`), `button_tooltip` is the
Friends button's tooltip, to which a host may add its shortcut, and `beta_note` is the line under the list's
`name_prompt` card, which shows on first run.

| Key | English |
|---|---|
| `button_label` | Friends |
| `tab_friends` | Friends |
| `tab_nearby` | Nearby |
| `search_placeholder` | Search names and IDs |
| `people_nearby` | People nearby |
| `back` | Back |
| `copy` | Copy |
| `copied` | Copied |
| `copy_your_id` | Copy your ID |
| `edit_name` | Change the name friends see |
| `conversation_search_placeholder` | Search this conversation |
| `attach_keys` | ↵ Attach · Esc Close |
| `attach_note` | Attaching sends nothing yet |
| `attach_files` | Attach files |
| `drop_hint` | Drop on a friend to send. Release on the Friends button to choose afterwards. |
| `drop_folders_refused` | Folders can’t be sent yet |
| `drop_not_a_file` | Links and special files can’t be sent. Drop the original file instead. |
| `drop_send_one` | Send 1 file to… |
| `drop_send_many` | Send {count} files to… |
| `drop_send_file` | Send {name} to… |
| `drop_send_file_and_more` | Send {name} and {count} more to… |
| `animals_title` | Choose an animal |
| `crop_title` | Crop your picture |
| `crop_use` | Use Picture |
| `cancel` | Cancel |
| `loading` | Loading… |
| `load_earlier` | Show earlier messages |
| `new_message` | New message ↓ |
| `new_messages` | {count} new messages ↓ |
| `link_open` | Open in Browser |
| `link_open_email` | New Email |
| `link_elsewhere` | Goes to {host}, not {shown} |
| `queued_note` | Messages and files send when {first} is nearby with ShenzhenPDF, Shenzhen Files or Shenzhen 3D open. |
| `show_all` | Show all |
| `save` | Save |
| `name_empty` | Type the name friends should see. |
| `name_saved` | Saved — friends now see {name} |
| `beta` | Beta |
| `button_tooltip` | Friends (Beta) |
| `beta_note` | Friends is in beta, so things may still change. |

## Limits

| Limit | Value | On excess |
|---|---|---|
| Frame | 8 MiB without the line feed | `goodbye` `frame_too_large`, close |
| Connections per helper | 64 | `goodbye` `too_many_clients` |
| Subscriptions per connection | 32 | `too_many_subscriptions` |
| Unanswered intents per connection | 64 | the helper stops reading until it has replied |
| Message text | 32,768 bytes UTF-8, so it fits one session frame (ADR 0001) | `invalid_field` |
| Files per `send_files`, attachments per message | 100, 20 | `too_many_files` |
| Name | 1 to 40 characters after trimming, no control characters | `name_invalid` |
| Filter and search query | 200 characters | `invalid_field` |
| `search_messages` limit | default 20, at most 50 | clamped |
| `conversation_media` limit | default 60, 1 to 100 | clamped |
| Picture input | 5 MiB decoded, 8192 px on the longer side | `picture_invalid` |
| Picture stored and sent | 256 × 256 px, at most 48 KiB (49,152 bytes), so it fits one session frame | re-encoded |
| Assistant scope | 64 conversations or all; 10 minutes | `scope_invalid` |
| Assistant results | 20 per search; excerpts 280 characters; reads 20 messages each side | clamped |
| Conversation window | 200 items, `load_earlier` adds 200 | — |
| `message_status` messages | 1 to 16 per subscription | `invalid_field` |
| Mentions per message | 20 | `invalid_field` when sending; plain text beyond them on arrival |
| Mention name | 64 characters (Unicode scalar values) | cut short when sending; plain text on arrival |
| File preview | 192 px on the longer side; 64,000 bytes of QOI between Macs; made within 2 s | smaller sizes tried; none after 2 s |
| Snapshot rate | 10 per second per subscription; progress 4 per second | coalesced |
| Visibility | 5 minutes from `start_visibility` | stops on both adapters at once |

## Schemas

The blocks below are machine-readable and are the field reference. `friends-protocol-check` parses them from
this file and validates every fixture against them, and fails when a schema has no fixture, so this document,
the fixtures and the views cannot drift apart silently.

Grammar, one rule per line, `#` starts a comment:

```text
path[?]: type[|type...] [when key=value[,value...]]
```

- `path` is dot-separated keys from the frame (or, in `type.*` blocks, from the typed object); `name[]` means
  every element of the array `name`.
- `?` after the path: the key may be absent. Without it the key must be present.
- Types: `string`, `integer`, `number`, `bool`, `object`, `array`, `null`, `any`, `enum(a,b,c)` (a string from
  the list), `@name` (an object matching block `type.name`). `|` joins alternatives; `null` must be listed for a
  value to be null.
- `when key=value` applies the rule only when `key`, a dotted path from the base object (no `[]`), holds one of
  the listed values; otherwise the rule is skipped and the key may be absent.
- Rules below a `null` value, or below an absent key that a `?` rule declares optional, are skipped: the parent's
  rule already decided whether that is allowed. `attachments?: array` with `attachments[]: @file` checks each
  attachment only when the list is present.

Block names: `frame.<type>` for frames, `snapshot.<view>` for a snapshot's view data, `intent.<type>` for
intents (beside the `frame.intent` envelope), `result.<intent>` for a reply's result, `type.<name>` for shared
objects. Fixture mapping: a snapshot uses `frame.snapshot` and `snapshot.<view>`; `hello`, `welcome`, `reply`
and `goodbye` use `frame.<type>`; each line of `fixtures/intents.jsonl` uses `frame.intent` and
`intent.<type>`; `fixtures/replies/<intent>.json` (successful replies) uses `frame.reply` and `result.<intent>`.
Failed replies are plain `reply` frames under `fixtures/frames/`.

### Frames

```schema frame.hello
type: enum(hello)
id: string
protocol.major: integer
protocol.minor: integer
protocol.min_major: integer
client.app_id: string
client.app_name: string
client.app_version: string
client.toolkit: enum(appkit,gtk4)
client.reveal_in: string
client.pid: integer
client.url_scheme?: string     # the app's URL scheme, where a notification's click opens it (§ Notifications)
embedded_helper: object|null
embedded_helper.version: string
embedded_helper.build_number: integer
embedded_helper.protocol.major: integer
embedded_helper.protocol.minor: integer
capabilities: array
capabilities[]: string
open_formats: array
open_formats[]: string
locale: string
```

```schema frame.welcome
type: enum(welcome)
re: string
protocol.major: integer
protocol.minor: integer
helper.version: string
helper.build_number: integer
helper.protocol.major: integer
helper.protocol.minor: integer
helper.pid: integer
handover: enum(none,scheduled)
capabilities: array
capabilities[]: string
limits.max_frame_bytes: integer
limits.max_message_bytes: integer
limits.max_files_per_send: integer
limits.max_subscriptions: integer
strings: object
strings.button_label: string
strings.tab_friends: string
strings.tab_nearby: string
strings.search_placeholder: string
strings.people_nearby: string
strings.requests?: string
strings.cancel_request?: string
strings.recent_friends?: string
strings.back: string
strings.copy: string
strings.copied: string
strings.copy_your_id: string
strings.edit_name: string
strings.conversation_search_placeholder: string
strings.attach_keys: string
strings.attach_note: string
strings.attach_files: string
strings.drop_hint: string
strings.drop_folders_refused: string
strings.drop_not_a_file: string
strings.drop_send_one: string
strings.drop_send_many: string
strings.drop_send_file: string
strings.drop_send_file_and_more: string
strings.animals_title: string
strings.crop_title: string
strings.crop_use: string
strings.cancel: string
strings.loading: string
strings.load_earlier: string
strings.new_message: string
strings.new_messages: string
strings.link_open: string
strings.link_open_email: string
strings.link_elsewhere: string
strings.queued_note: string
strings.show_all: string
strings.save: string
strings.name_empty: string
strings.name_saved: string
strings.beta: string
strings.button_tooltip: string
strings.beta_note: string
```

```schema frame.reply
type: enum(reply)
re: string|null              # null only when the frame being answered had no usable id
ok: bool
result: object when ok=true
error: @error when ok=false
```

```schema frame.snapshot
type: enum(snapshot)
subscription: string
view: enum(badge,list,nearby,conversation,details,profile,settings,message_status,join,received)
rev: integer
data: object
```

```schema frame.goodbye
type: enum(goodbye)
reason: enum(handover,shutdown,protocol_error,reset,too_many_clients)
message: string|null
successor: object when reason=handover
successor: null when reason=shutdown,protocol_error,reset,too_many_clients
successor.version: string
successor.build_number: integer
error: @error when reason=protocol_error
error: null when reason=handover,shutdown,reset,too_many_clients
```

```schema frame.intent
type: string
id: string
```

### Shared objects

```schema type.error
code: enum(bad_frame,frame_too_large,hello_required,protocol_unsupported,unknown_intent,invalid_field,not_found,not_allowed,rate_limited,too_many_subscriptions,identity_unavailable,name_invalid,id_invalid,id_is_yours,already_friends,blocked,not_friends,file_missing,folder_not_supported,too_many_files,source_changed,disk_full,picture_invalid,scope_invalid,stale,mention_mismatch,link_offline,link_changed,link_failed,too_many_links,friend_offline,friend_unsupported,internal,not_ready,connection_lost)
message: string|null
retryable: bool
details: object
```

```schema type.avatar
kind: enum(animal,image,placeholder)
initials: string
color: string
set: integer when kind=animal
index: integer when kind=animal
path: string when kind=image
```

```schema type.route
kind: enum(local,online,connecting,offline,none)
method: enum(lan,p2p_wifi,bluetooth,internet,relay)|null
label: string|null
carried?: array              # ADR 0027: the methods up now, the session's first, then its lanes', then `moving`'s
carried[]: enum(lan,p2p_wifi,bluetooth,internet,relay)
vpn?: object|null            # an Internet or relay route in `carried` through this side's VPN or the other side's
vpn.ours: bool
vpn.theirs: bool
moving?: array               # the methods that moved file bytes in the last 1.5 s: the only icons in their colours
moving[]: enum(lan,p2p_wifi,bluetooth,internet,relay)
moving_label?: string        # "Sending over Bluetooth": the icons' tooltip while `moving` has any
live_routes?: array          # every route a link is up on now, in the route order: one icon each
live_routes[]: @live_route
```

```schema type.live_route
method: enum(lan,p2p_wifi,bluetooth,internet,relay)
state: enum(carrying,idle)   # carrying: file bytes or their acknowledgements crossed it in the last 2 s
```

```schema type.action
action: enum(accept_request,decline_request,cancel_request,block,unblock,remove_friend,send_request,add_from_mention,accept_offer,decline_offer,cancel_transfer,cancel_message,retry_item,mark_verified,accept_key_change,dismiss_banner,start_visibility,stop_visibility,activate,reset_friends,delete_history,open_file,show_file,open_settings,add_from_link,receive_link,reset_friend_link,revoke_link,revoke_device,fetch_from_device,copy_from_devices,fetch_from_friend,boost_transfer,skip_boost,join_profile,cancel_join,approve_join,deny_join,choose_received_folder,open_join,allow_notifications,locate_file,scan_answer,compare_answer,compare_again,compare)
label: string
style: enum(primary,secondary,link,destructive)
note?: string|null
confirm?: @confirm|null      # ask first; reset_friends and remove_friend always carry one (remove_friend's may
                             # carry an `option`, § Shared objects, Action)
arm?: @arm|null              # ask for a second click first; block always carries one
then?: enum(open_join)|null  # reset_friends only, for the view: what it shows once the reset succeeded; never sent
path: string when action=open_file,show_file,locate_file
settings_target: enum(local_network_privacy,bluetooth_privacy,bluetooth,wifi,notifications) when action=open_settings
kind?: enum(id_changed,notifications) when action=dismiss_banner   # absent means id_changed
friends_id: string when action=add_from_mention,join_profile   # the intent's fields, sent as they are
identity_key: string when action=add_from_mention
name: string when action=add_from_mention
payload: string when action=add_from_link,receive_link   # the link's payload, sent as it is (§ Links)
link_id: string when action=revoke_link
device_id: string when action=revoke_device     # § Devices
device_id?: string           # also with copy_from_devices
stop?: bool                  # copy_from_devices only
join_id: string when action=approve_join,deny_join   # § Joining
yes: bool when action=scan_answer   # § Comparing
round: string when action=compare_answer
same: bool when action=compare_answer
```

```schema type.segment
text: string
url?: string
emphasis?: bool
match?: bool
mention?: integer            # index into the message item's `mentions` (§ Mentions)
```

```schema type.back
badge_count: integer
badge_label: string
accessibility_label: string
```

```schema type.footer
avatar: @avatar
name: string|null
name_placeholder: string
id_label: string
id_note: string|null         # null (older helpers sent a note while the ID was unreserved)
id_ready?: bool              # false while a new profile's ID is being set up: never show or copy friends_id then
friends_id: string
add_label: string
```

```schema type.empty
kind?: enum(searching,nobody,unavailable,no_match)
title: string
body: string|null
```

```schema type.confirm
title: string
body: string
confirm_label: string
cancel_label: string
destructive: bool            # draw the confirm button in the destructive color
option?: @confirm_option|null  # a checkbox under the body, unticked; ticked, the intent carries `field: true`
```

```schema type.confirm_option
label: string                # "Also delete chat history"
field: enum(delete_history)  # the intent field set to true when the box is ticked
```

### Views

```schema snapshot.badge
data.count: integer
data.label: string
data.accessibility_label: string
```

```schema snapshot.list
data.query: string
data.banner: @banner|null
data.name_prompt: @name_prompt|null
data.rows: array
data.rows[]: @list_row
data.empty: @empty|null
data.footer: @footer
data.state?: enum(normal,device_removed)   # present while the helper announces `devices` (§ Devices)
data.removed?: @device_removed|null        # set exactly while state is device_removed
data.join_requests?: array                 # present while the helper announces `devices` (§ Joining)
data.join_requests[]: @join_request
data.join?: @join_offer|null              # present while the helper announces `devices` (§ Joining, Offering it)
```

```schema type.device_removed
title: string
body: string
action: @action               # reset_friends, with its confirm
```

```schema type.banner
kind: enum(id_changed,identity_unavailable,update_required,friend_update_required,notifications)
text: string
action: @action|null
dismiss?: @action|null       # notifications: Not Now (dismiss_banner)
```

```schema type.name_prompt
title: string
placeholder: string
note: string
```

```schema type.list_row
conversation_id: string
avatar: @avatar
title: string
subtitle: string
time_label: string
route: @route
unread: bool
waiting: @waiting|null
blocked: bool
id_confirmed: bool           # the Friends host confirmed this person holds the Friends ID
id_confirmed_label: string|null  # tooltip and accessible name of the mark; null unless id_confirmed
style: enum(normal,muted)
drop_label: string|null
drop_refusal: string|null    # why the row refuses dragged files; null when it accepts them
accessibility_label: string
actions: array
actions[]: @row_action
request_direction?: string   # nearby.requests, incoming or outgoing, only on request rows
unconfirmed_answer?: bool    # retain the full ID subtitle when true
mentionable?: bool           # clients that declared mentions: the @ picker offers this person
kind?: enum(person,you)      # present while the helper announces `devices`; `you` is the You row
menu?: array                 # clients that declared list.menu: the row's context menu; empty on the You row
menu[]: @action
found?: @found|null          # clients that declared nearby.found: how a friend nearby was found; null otherwise
```

```schema type.found
methods: array               # every discovery method that sees the person now: lan, p2p_wifi, bluetooth, in that order
methods[]: enum(lan,p2p_wifi,bluetooth)
label: string                # "Local network and Bluetooth"
```

```schema type.row_action
action: enum(accept_request,decline_request,block)
icon: enum(accept,decline,block)
title: string|null           # the word the button shows (Accept, Decline); null: the icon alone (Block)
label: string                # tooltip and accessible name
arm: @arm|null               # ask for a second click first
```

```schema type.arm
label: string                # what the armed pill shows: "Block?"
accessibility_label: string  # the armed pill's tooltip and accessible name
seconds: integer             # how long the pill waits for the second click
```

```schema type.waiting
kind: enum(request,offer,key_change)
label: string
```

```schema snapshot.nearby
data.query: string
data.visibility: @visibility
data.methods: array
data.methods[]: @method_state
data.alert: @alert|null
data.note: @note|null
data.status: @status|null
data.people: array
data.people[]: @nearby_person
data.empty: @empty|null
data.footer: @footer
```

```schema type.visibility
state: enum(hidden,visible,unavailable)
title: string|null
body: string|null
remaining_label: string|null
remaining_accessibility_label: string|null
deadline: string|null        # informational; views show remaining_label
action: @action|null
```

```schema type.method_state
method: enum(network,bluetooth)
state: enum(not_asked,starting,working,denied,radio_off,unavailable)
label: string
```

```schema type.alert
title: string
body: string
action: @action|null
```

```schema type.note
text: string
action: @action|null
```

```schema type.status
kind: enum(searching)
label: string
```

```schema type.nearby_person
nearby_id: string|null
conversation_id: string|null
avatar: @avatar
title: string
subtitle: string
status_label: string|null
action: @action|null
accessibility_label: string
found?: @found|null          # clients that declared nearby.found: how they were found; null when nothing sees them
```

```schema snapshot.conversation
data.conversation_id: string
data.header: @header
data.back: @back
data.search_placeholder: string
data.has_earlier: bool
data.items: array
data.items[]: @item
data.banner?: @banner          # update_required or friend_update_required
data.highlight_item_id: string|null
data.request: @request_card|null
data.composer: @composer
data.compare_waiting?: @compare_waiting
```

```schema type.header
title: string
subtitle: string|null
route: @route
avatar: @avatar
details_available: bool
accessibility_label: string
```

```schema type.item
kind: enum(day,message,transfer,event)
item_id: string
label: string when kind=day
time_label: string|null when kind=message   # null within 5 minutes of the message before it
time_label: string when kind=transfer,event
direction: enum(in,out) when kind=message,transfer
text: string when kind=message,event
text_format: enum(markdown) when kind=message   # how the host shows `text`; unknown values show as plain text
segments: array when kind=message
segments[]: @segment when kind=message
status: @message_status|null when kind=message
assistant_label: string|null when kind=message,transfer   # set when the assistant sent it (via_assistant)
transfer_id: string when kind=transfer
file: @file_info when kind=transfer
meta_label: string when kind=transfer
state: enum(queued,offered,waiting_for_you,sending,receiving,delivered,received,declined,cancelled,failed,on_device,fetching,missing,gone) when kind=transfer
status_label: string when kind=transfer
route_note: string|null when kind=transfer
route?: @route when kind=transfer   # present while a file copies here from another of the person's computers (§ Devices)
progress: @progress|null when kind=transfer
route_segments?: array when kind=transfer   # client capability transfers.progress: how a delivered, received, cancelled or failed file went through (§ Fast transfers, How it went through)
route_segments[]: @transfer_segment when kind=transfer
thumbnail: @thumbnail|null when kind=transfer   # the file's preview (§ Thumbnails); null: draw the type's icon
actions: array when kind=message,transfer
actions[]: @action when kind=message,transfer
mentions?: array when kind=message   # present when a mention shows as a link (§ Mentions)
mentions[]: @mention when kind=message
highlighted: bool
accessibility_label: string
```

```schema type.mention
url: string                  # the link's destination in `text`; views compare it, never parse it
kind: enum(friend,you,stranger)
label: string                # "@Mei Lin", what the link shows
tooltip: string|null
conversation_id: string|null # a friend's conversation, which a click opens
card: @mention_card|null     # what a click on a stranger shows
```

```schema type.mention_card
title: string                # the name the sender wrote
id_label: string             # "Friends ID brave‑otter"
status_label: string|null    # "Request sent", "Blocked", or why the link no longer matches
conversation_id: string|null # the person's row, for accept_request, decline_request and block
actions: array
actions[]: @action
```

```schema type.message_status
state: enum(queued,connecting,sending,delivered,failed,cancelled)
label: string
```

```schema type.file_info
name: string
kind_label: string
size_label: string
size_bytes: integer
path: string|null            # set once the file is on this Mac (received, verified)
type_identifier: string|null # the uniform type identifier its name's extension names, for the type's icon
extension: string|null       # lowercase, without the dot
```

```schema type.thumbnail
path: string                 # a PNG in the helper's cache; the only thing views load
width: integer               # pixels, 1 to 192
height: integer
source: enum(sender,local)   # the sender's picture, or one made on this Mac from the file
```

```schema type.progress
fraction: number
determinate: bool
accessibility_label: string
routes?: array               # client capability transfers.progress (§ Fast transfers, Progress by route): its icons
routes[]: @transfer_route
segments?: array             # the bar split by what each route carried; fractions of the whole file
segments[]: @transfer_segment
amount_label?: string        # "31.2 MB of 48 MB · 65 % · 12.4 MB/s", under the bar on the left
time_left_label?: string|null # "2 s left", or "Finishing…", on the right
detail_label?: string|null   # "Via Same Wi-Fi + Bluetooth · From 2 of your computers", the line under them
finishing?: bool             # the whole file is being checked: a full bar that moves gently
```

```schema type.transfer_route
method: enum(lan,p2p_wifi,bluetooth,internet,relay)
active: bool                 # carrying the file right now; false: carried some of it earlier (drawn as an outline)
label: string                # "Bluetooth · in use", the icon's tooltip and accessibility label
```

```schema type.transfer_segment
method: enum(lan,p2p_wifi,bluetooth,internet,relay)
fraction: number
```

```schema type.request_card
direction: enum(incoming,outgoing)
avatar: @avatar
title: string
subtitle: string
code_prompt: string|null
comparison_code: string|null
comparison_code_accessibility_label: string|null
actions: array
actions[]: @action
footnote: string|null
```

```schema type.composer
visible: bool
enabled: bool
placeholder: string
hint: array
hint[]: @segment
send_label: string
note: string|null
accepts_drops: bool
max_text_bytes: integer
mention_note?: string|null   # clients that declared mentions: the line under the @ picker
```

```schema snapshot.details
data.conversation_id: string
data.title: string
data.back: @back
data.avatar: @avatar
data.route: @route
data.friends_id: string|null
data.id_label: string|null
data.id_confirmed: bool
data.id_confirmed_label: string|null
data.copy_id_accessibility_label: string|null
data.verification: @verification
data.auto_accept: @auto_accept
data.received: @received|null
data.key_change: @key_change|null
data.actions: array
data.actions[]: @action
```

```schema type.verification
state: enum(verified,unverified)
label: string
body: string|null
comparison_code: string|null
comparison_code_accessibility_label: string|null
action: @action|null
warning?: bool
scan?: bool
compare?: bool
waiting?: bool
checked_at?: int|null
question?: @scan_question|null
```

```schema type.scan_question
conversation_id: string
title: string
text: string
actions: array
actions[]: @action
```

```schema type.compare_waiting
text: string
action: @action
```

```schema type.auto_accept
available: bool
enabled: bool
title: string
body: string
```

```schema type.received
label: string
count: integer
action: @action|null
```

```schema type.key_change
title: string
body: string
actions: array
actions[]: @action
```

```schema snapshot.profile
data.title: string
data.back: @back
data.name.label: string
data.name.value: string|null
data.name.placeholder: string
data.name.max_length: integer
data.picture.avatar: @avatar
data.picture.choose_label: string
data.picture.own_picture_label: string
data.picture.animal_set: integer
data.picture.selected_index: integer|null
data.id.label: string
data.id.friends_id: string
data.id.state: enum(unreserved,waiting,setting_up,reserved,changed,unavailable)
data.id.note: string|null         # null while unreserved
data.id.copy_label: string
data.id.qr_label: string|null     # null in M1: nothing reads the QR yet
data.id.qr_payload: string|null
data.add.label: string
data.add.placeholder: string
data.add.button_label: string
data.add.hint: string
data.links?: object|null          # present while the helper announces `links` (§ Links)
data.links.title: string          # "Your links"
data.links.friend.label: string
data.links.friend.url: string     # Copy puts this on the pasteboard
data.links.friend.note: string
data.links.friend.copy_label: string
data.links.friend.reset: @action  # reset_friend_link, with confirm
data.links.downloads_label: string
data.links.downloads_empty: string|null   # while there is no download link
data.links.downloads: array
data.links.downloads[].link_id: string
data.links.downloads[].file_name: string
data.links.downloads[].downloads_label: string   # "3 downloads"
data.links.downloads[].expires_label: string     # "Expires in 6 days"
data.links.downloads[].revoke: @action           # revoke_link with the action's own link_id
data.devices?: object|null        # present while the helper announces `devices` (§ Devices)
data.devices.title: string        # "Your computers"
data.devices.add: @device_add|null   # how to add another computer or phone; null on a removed computer
data.devices.rows: array          # this computer first, then the others by when they joined
data.devices.rows[]: @device_row
data.devices.files?: object|null       # files only on the other computers
data.devices.files.count: integer
data.devices.files.size_bytes: integer
data.devices.files.copying: bool
data.devices.files.label: string
data.devices.files.action: @action     # copy_from_devices, with stop while they copy
data.devices.only_here?: object|null   # files no other computer has
data.devices.only_here.count: integer
data.devices.only_here.size_bytes: integer
data.devices.only_here.label: string
```

```schema type.device_row
device_id: string
name: string                 # "Sam’s Mac mini"
system: string               # "macOS 26.1", "Linux"
last_connected: string       # "This computer", "Now", "5 min ago", "Yesterday", "3 Oct", or never
detail: string               # system and last_connected as one line: "macOS 15.7 · Now"
this_computer: bool
state: enum(connected,not_connected,never_connected)
route?: @route               # the live session's route; kind none on this computer's row and one not connected
accessibility_label: string
rename: @device_rename|null  # this computer's row only
remove: @action|null         # revoke_device with confirm; null on this computer's row
```

```schema type.device_add
title: string                # "Add a computer or phone"
steps: array                 # what to do, in order, display-ready; one names the ID
steps[]: string
friends_id: string           # the ID to type on the other computer or phone, ASCII, for Copy
```

```schema type.join_offer
note: string                 # what joining does, in one line
action: @action              # labelled "Use my existing profile…": open_join, or reset_friends with confirm and then
```

```schema type.device_rename
label: string
placeholder: string
button_label: string         # sends rename_device with the typed name
max_bytes: integer           # 64, UTF-8
```

```schema snapshot.settings
data.name.label: string
data.name.note: string
data.name.value: string|null
data.name.placeholder: string
data.id.label: string
data.id.note: string
data.id.friends_id: string
data.id.copy_label: string
data.received.label: string      # "Save received files to"
data.received.value?: string     # with `received.folder`: the folder's name, "Downloads" by default
data.received.note: string       # "" on a computer; views hide an empty note
data.received.path?: string|null # with `received.folder`: the folder; null on phones
data.received.action: @action|null   # show_file with the folder; null on phones
data.received.change?: @action|null  # with `received.folder`: choose_received_folder "Change…"; null on phones
data.auto_accept.label: string
data.auto_accept.note: string
data.auto_accept.action_label: string  # "Choose friends…" (a switch per friend); hidden while `friends` is empty
data.auto_accept.friends: array
data.auto_accept.friends[].conversation_id: string
data.auto_accept.friends[].title: string
data.auto_accept.friends[].avatar: @avatar
data.auto_accept.friends[].enabled: bool
data.history.label: string
data.history.note: string        # "Stored on this computer…"; "this device" with `files.share`
data.history.action_label: string
data.history.confirm: @confirm
data.reset: object|null          # null in a guest app (`friends.guest`)
data.reset.label: string
data.reset.note: string
data.reset.action_label: string
data.reset.confirm: @confirm
data.join?: object                # with `devices`, while offered: using an existing profile here (§ Joining)
data.join.label: string           # the row's heading
data.join.note: string
data.join.action: @action         # open_join, or reset_friends with confirm and then
data.nearby?: object|null         # the helper's Nearby line; absent from a helper without one
data.nearby.label: string         # "Nearby"
data.nearby.note: string
data.nearby.action: @action|null  # activate (Allow, Try Again) or open_settings
data.notifications?: object|null  # with `notifications` (§ Notifications); this device only
data.notifications.label: string  # "Notifications"
data.notifications.enabled.label: string   # "Show notifications"
data.notifications.enabled.value: bool
data.notifications.preview.label: string   # "Show message text"
data.notifications.preview.note: string
data.notifications.preview.value: bool
data.notifications.note: string   # the permission's state, or the iPhone note; "" when nothing to say
data.notifications.action: @action|null    # allow_notifications or open_settings (notifications)
data.notifications.background?: object|null  # Android hosts with `background.reachable`
data.notifications.background.label: string  # "Stay reachable in the background"
data.notifications.background.note: string   # what it costs in battery
data.notifications.background.value: bool
data.notifications.mobile_data?: object|null  # Android phones
data.notifications.mobile_data.label: string  # "Use mobile data"
data.notifications.mobile_data.note: string   # "Friends also sends and receives over mobile data, even on Wi-Fi."
data.notifications.mobile_data.value: bool
```

```schema snapshot.my_code
data.friends_id: string|null
data.size: int|null
data.squares: string|null
data.question: @scan_question|null
```

```schema snapshot.compare
data.conversation_id: string
data.state: string
data.title: string
data.text: string
data.words: array
data.words[].emoji: string
data.words[].name: string
data.round: string
data.actions: array
data.actions[]: @action
```

```schema snapshot.received
data.files: array                 # newest first, at most 100
data.files[].transfer_id: string
data.files[].path: string         # where it was published
data.files[].file_name: string    # the path's last component
data.files[].received_at: integer # Unix seconds when it was published
data.files[].source: enum(friend,link,device)
```

```schema snapshot.message_status
data.messages: array
data.messages[].message_id: string
data.messages[].status: @message_status
```

### Intents

```schema type.file
path: string
display_name?: string
revision?: @revision|null
document?: @document|null      # with files.documents: the file is this document's archive (§ Intents, Documents)
```

```schema type.document
comments?: integer
pictures?: integer
files?: integer
```

```schema type.revision
source: string
document_id: string
revision_id: string
label?: string|null
sha256?: string|null
size: integer
```

```schema intent.ping
type: enum(ping)
```

```schema intent.activate
type: enum(activate)
```

```schema intent.subscribe
view: enum(badge,list,nearby,details,profile,settings,message_status,join,received)
params?: object|null
params.conversation_id?: string
params.message_ids?: array
params.message_ids[]: string
```

```schema intent.unsubscribe
subscription: string
```

```schema intent.set_filter
subscription: string
query: string
```

```schema intent.open_conversation
conversation_id: string
message_id?: string|null
```

```schema intent.load_earlier
subscription: string
```

```schema intent.send_message
conversation_id: string
text: string
client_token: string
attachments?: array
attachments[]: @file
via_assistant?: bool         # the host's assistant sends it for the person (§ Intents)
mentions?: array             # one per U+FFFC in text, in order (§ Mentions)
mentions[].conversation_id: string
```

```schema intent.send_files
conversation_id: string
files: array
files[]: @file
client_token: string
via_assistant?: bool
```

```schema intent.cancel_transfer
transfer_id: string
```

```schema intent.accept_offer
transfer_id: string
```

```schema intent.decline_offer
transfer_id: string
```

```schema intent.retry_item
item_id: string
```

```schema intent.cancel_message
message_id: string
```

```schema intent.accept_request
conversation_id: string
```

```schema intent.decline_request
conversation_id: string
```

```schema intent.cancel_request
conversation_id: string
```

```schema intent.send_request
nearby_id: string
```

```schema intent.add_by_id
friends_id: string
```

```schema intent.add_from_mention
friends_id: string
identity_key: string
name: string
```

```schema intent.block
conversation_id: string
```

```schema intent.unblock
conversation_id: string
```

```schema intent.remove_friend
conversation_id: string
delete_history?: bool        # also delete this conversation's history, as delete_history does
```

```schema intent.mark_verified
conversation_id: string
comparison_code?: string|null
```

```schema intent.name_readings
```

```schema intent.scan_contact
text: string
raw?: string|null
camera: bool
conversation_id?: string|null
```

```schema intent.scan_answer
conversation_id: string
yes: bool
```

```schema intent.compare_answer
conversation_id: string
round: string
same: bool
```

```schema intent.compare_again
conversation_id: string
```

```schema intent.accept_key_change
conversation_id: string
comparison_code?: string|null
```

```schema intent.set_name
name: string
```

```schema intent.set_picture
picture.kind: enum(animal,image)
picture.set: integer when picture.kind=animal
picture.index: integer when picture.kind=animal
picture.data_base64?: string
picture.path?: string
picture.crop?: object|null
picture.crop.x: integer
picture.crop.y: integer
picture.crop.side: integer
```

```schema intent.set_auto_accept
conversation_id: string
enabled: bool
```

```schema intent.set_received_folder
path: string                 # an absolute folder path
```

```schema intent.dismiss_banner
kind: enum(id_changed,notifications)
```

```schema intent.set_focus
conversation_id: string|null
```

```schema intent.set_notifications
enabled?: bool
preview?: bool
background?: bool
mobile_data?: bool
```

```schema intent.allow_notifications
type: enum(allow_notifications)
```

```schema intent.test_notification_response
key: string
action: enum(open,reply)
text?: string
```

```schema intent.start_visibility
type: enum(start_visibility)
```

```schema intent.stop_visibility
type: enum(stop_visibility)
```

```schema intent.search_messages
query: string
conversation_id?: string|null
limit?: integer
offset?: integer
```

```schema intent.conversation_media
conversation_id: string
kind: "media"|"files"|"links"|"voice"
before?: string|null         # a result's cursor as it was; without it the newest
limit?: integer
```

```schema intent.storage
```

```schema intent.clear_storage
conversation_id?: string     # left out: every chat; null and "" are refused
kinds: array                 # at least one of "media", "voice", "files"
kinds[]: string
```

```schema intent.assistant_open_scope
scope.kind: enum(conversations,all)
scope.conversation_ids: array when scope.kind=conversations
scope.conversation_ids[]: string when scope.kind=conversations
```

```schema intent.assistant_search
scope_id: string
query: string
limit?: integer
```

```schema intent.assistant_read
scope_id: string
message_id: string
before?: integer
after?: integer
```

```schema intent.assistant_close_scope
scope_id: string
```

```schema intent.delete_history
conversation_id?: string|null
```

```schema intent.reset_friends
confirm: enum(reset)
```

```schema intent.open_link
payload: string               # f. or d. and the base64url payload, as the app's URL carried it (§ Links)
```

```schema intent.add_from_link
payload: string
```

```schema intent.receive_link
payload: string
```

```schema intent.make_download_link
file: @file
expires_days: integer          # 1, 7 or 30
```

```schema intent.reset_friend_link
type: enum(reset_friend_link)
```

```schema intent.revoke_link
link_id: string
```

```schema intent.revoke_device
device_id: string
```

```schema intent.rename_device
name: string                 # this computer's new name
```

```schema intent.fetch_from_device
transfer_id: string
```

```schema intent.copy_from_devices
device_id?: string           # only what no other computer has but this one
stop?: bool
```

```schema intent.fetch_from_friend
transfer_id: string
```

```schema intent.boost_transfer
transfer_id: string
```

```schema intent.skip_boost
transfer_id: string
```

```schema intent.set_shared_folders
conversation_id: string
folders: array
folders[].path?: string              # a folder of this device
folders[].name?: string              # a list folder's name
folders[].items?: array              # with name: absolute paths of its files and folders
folders[].items[]: string
```

```schema intent.list_shared_folders
type: enum(list_shared_folders)
```

```schema intent.browse_shared
conversation_id: string
folder_id?: string|null              # absent: the friend's shared folders
path?: string                        # inside the folder, "/"-separated; "" for the folder itself
```

```schema intent.stat_shared
conversation_id: string
folder_id: string
path?: string
```

```schema intent.copy_shared
conversation_id: string
folder_id: string
path?: string
destination?: string|null            # an absolute folder; absent: where received files go
```

```schema intent.disable
type: enum(disable)
```

`intents.jsonl` holds one example of every intent, including all three forms of `set_picture`; `hello` has its
own fixture (`fixtures/frames/hello.json`).

Fixtures are strict where receivers are lenient: on the wire unknown fields are ignored, but a fixture field that
no rule here declares fails `friends-protocol-check`, so nothing reaches the views without being documented.

### Results

```schema result.subscribe
result.subscription: string
```

```schema result.open_conversation
result.subscription: string
result.conversation_id: string
```

```schema result.send_message
result.message_id: string
result.transfer_ids: array
result.transfer_ids[]: string
```

```schema result.send_files
result.transfer_ids: array
result.transfer_ids[]: string
```

```schema result.add_by_id
result.conversation_id: string
result.message: string
```

```schema result.add_from_mention
result.conversation_id: string
result.message: string
```

```schema result.name_readings
result.readings: string
```

```schema result.scan_contact
result: enum(checked,wrong,other,friend,unavailable,own,new)
title?: string        # not with new, nor with friend when the intent named no conversation
text?: string         # as title; not with own
conversation_id?: string   # not with own, new
friends_id?: string   # new only
```

```schema result.open_link
result.card.kind: enum(friend,download)
result.card.title: string             # "Add Mei?", or the file's name
result.card.subtitle: string|null     # "Friends ID brave‑otter", or its size and who sends it
result.card.note: string|null
result.card.avatar: @avatar|null
result.card.actions: array
result.card.actions[]: @action
```

```schema result.add_from_link
result.conversation_id: string
result.message: string
```

```schema result.receive_link
result.conversation_id: string
result.message: string
```

```schema result.make_download_link
result.url: string
result.link_id: string
result.message: string
```

```schema result.start_visibility
result.deadline: string
```

```schema result.search_messages
result.next_offset?: integer         # with include_groups, while more is true: the offset of the next page (a page may hold fewer than limit)
result.results: array
result.results[].conversation_id: string
result.results[].message_id: string
result.results[].conversation_title: string
result.results[].avatar: @avatar
result.results[].sender_label: string
result.results[].time_label: string
result.results[].excerpt: array
result.results[].excerpt[]: @segment
result.more: bool
result.empty_label: string|null
```

```schema result.conversation_media
result.items: array                  # each as in the conversation's own view (a group's as its messages), without day rows, events and what was deleted or taken back
result.items[].timestamp_ms: integer # when it was sent
result.more: bool
result.cursor: string|null           # for before; null when more is false. It holds when messages come, or the last item is deleted
result.kinds?: array                 # without before: which of the four the chat has anything of
result.kinds[]: string
```

```schema result.storage
result.chats: array
result.chats[].conversation_id: string
result.chats[].title: string
result.chats[].avatar: @avatar
result.chats[].media_bytes: integer  # this and the next two: what clear_storage would delete now
result.chats[].voice_bytes: integer
result.chats[].files_bytes: integer
result.chats[].count: integer        # how many files those are
result.chats[].kept_bytes: integer   # what it would leave
result.messages_bytes: integer       # the messages themselves
result.other_bytes: integer          # previews, stickers, pictures of people and chats
```

```schema result.clear_storage
result.freed_bytes: integer
result.kept: integer                 # files of these kinds that stayed
```

```schema result.assistant_open_scope
result.scope_id: string
result.expires_at: string
result.conversation_count: integer
```

```schema result.assistant_search
result.results: array
result.results[].conversation_id: string
result.results[].conversation_title: string
result.results[].message_id: string
result.results[].sender_label: string
result.results[].sent_at: string
result.results[].excerpt: string
result.truncated: bool
```

```schema result.assistant_read
result.conversation_id: string
result.conversation_title: string
result.messages: array
result.messages[].message_id: string
result.messages[].sender_label: string
result.messages[].sent_at: string
result.messages[].text: string
result.truncated: bool
```

```schema result.set_shared_folders
result.folders: array
result.folders[].folder_id: string
result.folders[].name: string
result.folders[].kind: enum(folder,list)
```

```schema result.list_shared_folders
result.friends: array
result.friends[].conversation_id: string
result.friends[].name: string|null
result.friends[].folders: array
result.friends[].folders[].folder_id: string
result.friends[].folders[].name: string
result.friends[].folders[].kind: enum(folder,list)
result.friends[].folders[].path: string|null
result.friends[].folders[].items: integer|null
```

```schema result.browse_shared
result.folders?: array               # without folder_id
result.folders[].folder_id: string
result.folders[].name: string
result.folders[].kind: enum(folder,list)
result.entries?: array               # with folder_id
result.entries[].name: string
result.entries[].path: string
result.entries[].kind: enum(file,folder)
result.entries[].size?: integer
result.entries[].modified: integer
```

```schema result.stat_shared
result.entry: object
result.entry.name: string
result.entry.kind: enum(file,folder)
result.entry.size?: integer
result.entry.modified?: integer
```

```schema result.copy_shared
result.copy_id: string
result.files: integer
result.bytes: integer
```

## Friends protocol 1 and 2

What two helpers speak to each other over a session, not this document's version (still 1.0) and not the host's
protocol numbers (HOST-PROTOCOL.md). Views need no change for either: both speak the same frames at session minor 4;
protocol 2 only adds handshake capability bits and one BOOST Abilities bit, so where a protocol 1 peer is involved
the helper decides and the snapshot shows the result ([ADR 0024](docs/adr/0024-friends-protocol-1-and-2.md)).

- **Friends protocol 1**: every release up to ShenzhenPDF and Shenzhen Files 26.11.19-1 and Shenzhen 3D 0.2.10 (tags
  `pdf/26.11.19-1`, `files/26.11.19-1`, `3d/preview-0.2.10`). Its handshakes set none of capability bits 6, 7 and 8,
  its sessions are ChaChaPoly throughout, it copies files between one person's computers by itself, it uses direct
  Wi-Fi without the owner's rule, and its Rust helper names no pieces in the HAVEs of a copy or a pull.
- **Friends protocol 2**: every helper since. Each handshake with fast transfers sets bit 8; a helper that sets it
  also knows bits 6 and 7 and BOOST's Abilities bit 4, so a missing bit 6 or 7 from it means "not now" or "no
  hardware AES". Logs name the peer's protocol on every session that comes up ("Friends protocol 2").

Support for protocol 1 peers is removed after **2027-06-30**; until then a protocol 2 helper behaves with one as
follows. Every path in the code that exists only for a protocol 1 peer carries the comment
`FRIENDS-PROTOCOL-1: remove after 2027-06-30`.

| Difference | Protocol 1 | Protocol 2 | A protocol 2 helper with a protocol 1 peer |
|---|---|---|---|
| Protocol marker | No bit 8 | Bit 8 in every handshake with fast transfers | Opens the session as usual and logs "Friends protocol 1" |
| Session cipher (ADR 0018 § 9.2 (c)) | ChaChaPoly throughout | Bit 7 where the processor has hardware AES; when both set it, AES-256-GCM from each direction's second message | No bit 7 from the peer: ChaChaPoly throughout, as between two protocol 1 helpers |
| Direct Wi-Fi rule (ADR 0022) | Direct Wi-Fi whenever a route offers it, on a Wi-Fi network too | Bit 6 while this device is on no Wi-Fi network, or is a phone on mobile data; a session or lane on `p2p_wifi` stays open only when both handshakes set it | Never direct Wi-Fi with it: a session or lane on `p2p_wifi` closes as soon as it is up (not counted as a failure; when this side dialled, that endpoint is left off direct Wi-Fi a while) and the next route carries the conversation and its files |
| Wi-Fi Direct boost (ADR 0019, 0022) | BOOST without Abilities bit 4 | Bit 4 in PROPOSE and READY while the rule allows it here; a boost needs it from both | Declines its PROPOSE, and its READY to ours, as unsupported: the file stays on the route it had |
| Piece HAVEs on Bluetooth copies (ADR 0018 § 3) | The Rust helper names no pieces for a copy or a pull (the Mac's helper always did) | Every helper names the pieces each PART completes, on Bluetooth, to a peer that sets bit 3 | Sends piece HAVEs to it (a protocol 1 peer sets bit 3 and reads Pieces); serving a copy to a protocol 1 Rust helper over Bluetooth, hears none within 1 s and leaves that link unpaced, as before the pace |
| Bluetooth dial between a Mac and an Android phone | The Mac dials at once; the phone dials with 27-byte packets | The phone asks for full-size packets and the 2M PHY before the channel opens; the Mac waits 8 s for a phone whose last session here set bit 8 | A Mac dials a protocol 1 phone at once (its own dial is faster than that phone's); a protocol 2 phone and a protocol 1 Mac may both dial, and the race keeps one session |
| Copies between one person's computers (ADR 0023) | A computer pulls files up to 25 MB, and You files of any size, by itself | Nothing copies until the person presses Download here on that computer | Serves every pull the protocol 1 computer makes, as before; pulls nothing from it until Download here. No bit: a copy is always the receiver's request |
| Lanes for pulls (ADR 0025) | No lane with an own device; Get again only on the session (so too the protocol 2 releases up to 26.11.29-1) | The puller dials a lane when the pull is slow; WANT BLOCKS on a lane is served there | Its CLOSE `lane refused` leaves an own-device copy on the sync session; it serves an AGAIN WANT BLOCKS on a lane as the session's, which the pull counts as the session's; no stop HAVE goes to a lane that never came up |
| Piece asks in pulls (ADR 0018 § 9.6) | No bit 9: a pull asks it for whole blocks (WANT BLOCKS), so too earlier protocol 2 releases | Bit 9 in every handshake with fast transfers; a pull asks a holder that sets it for 256 KiB slices (WANT with Pieces) and drops slices with a HAVE's Pieces | Asks it for whole blocks with WANT BLOCKS, and names whole blocks only in its HAVEs |
| Files of groups from several friends | No bit 26: a group's file comes whole from the group's creator, on `[2,"fetch",group,file]` | Bit 26 in every handshake with fast transfers; a pull asks the creator and the friends in the group who set it, by the file's copy ID (§ Files of groups from several friends) | Is never asked so, and gives files as before; while the creator's helper is one, connected, the file comes from it alone |
| A data channel and iroh to the same friend | No bit 29: a direct data channel stays, for calls, and an iroh connection on the same route is closed as its duplicate | Bit 29 in the capabilities, with calls that go on over another connection: both stay at first; once iroh could take the data channel's place for 2 s (no worse by the way it takes, something received on it), the device with the lower key closes the data channel with `superseded`, never while a group's call runs on it. A lane for files counts for neither | Is raced as before, on both sides |
| Network status for the route planner (ADR 0027) | No STATUS; PING carries no field | Field 57 of PING, STATUS: Wi-Fi and LAN as hashes keyed by the session, Internet, VPN kind, NAT class, Bluetooth, power and measured rates (byte layout in ADR 0027 § 1, vectors in `fixtures/routes/status-vectors.json`); sent at session start, on every change and once a second while a file moves | A released helper skips the field as an unknown tag; its peer plans from what it sees (sightings, live routes, measurements) and today's defaults for the rest, and shows no VPN for that side |

## Changing this protocol

Until the first release ships, version 1.0 is still being written: no released app speaks it, so additions land in
1.0 itself, with their schema and fixture, without a minor bump. From the first release on, these rules apply:

- **Adding** an optional field, an intent, a view, an action, an error code or a capability is a minor change:
  bump `SZFRIENDS_PROTOCOL_MINOR` in `client/szfriends_client.h`, document it here with its schema and a
  fixture, and make the helper send it only to clients that negotiated that minor.
- **Removing or changing** the meaning or type of anything is a major change. The helper keeps speaking the
  previous major for one major version, so an older app keeps working beside a newer one.
- Never change the frozen frames (§ Handshake).
- Every change updates the golden fixtures in the same commit; `make -C portable friends-tests` must pass.
