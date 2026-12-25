# Friends groups

Groups support text, explicit invitations, local history and storage receipts. The creator chooses who is asked in, and can add and remove people later; in groups of friends without `distribution` the roster is fixed.

| Mode | Required helper capability | Who needs to be friends | When messaging starts |
| --- | --- | --- | --- |
| Creator distributes messages | `groups.owner` | Each guest and the creator | The creator can send once the first guest joins. Each guest can send once the creator acknowledges their join. |
| Mutual friends | `groups` | Every pair | Everyone must join and each sender must receive all its announcement receipts. |

In a creator-distributed group, the creator is a participant who can read messages. Each guest sends only to the creator. The creator checks membership and the author's signature before forwarding to guests who have already joined, excluding the author. Guests need no direct relationship with each other. A late joiner receives no earlier posts. One guest declining has no effect on anyone else's membership. In a mutual group one decline closes the group for everyone.

The creator's device must run to distribute posts, including ones that arrived by offline mailbox. Other members trust the creator to choose the audience and distribute messages. The creator can omit, delay or reorder posts and attest to membership of an unfamiliar author. The creator cannot forge that author's signature. Authors expose their public identity and signed profile alias to recipients. Members can copy the contents. Neither mode includes mutable membership, attachments or a shared group key.

## Client contract

Use the existing IPC framing and subscription revisions. Check for `groups.owner` before sending `distribution` to avoid accidental creation of a mutual group on older helpers. Omit the field for mutual groups. The helper still advertises `groups` for existing groups.

| Intent | Fields | Result |
| --- | --- | --- |
| `create_group` | `title`, `conversation_ids`, `client_token`, optional `distribution` set to `"owner"` | `group_id` |
| `subscribe` | `view` = `groups` | `subscription` |
| `subscribe` | `view` = `group_conversation`, `params.group_id` | `subscription` |
| `group_members` | `group_id`, optional nonnegative `offset`, default 0 | `members`, `member_offset`, `has_more_members` |
| `accept_group` or `decline_group` | `group_id` | Empty object |
| `send_group_message` | `group_id`, `text`, `client_token` | `message_id` |
| `load_earlier` or `unsubscribe` | `subscription` | Empty object |

Select at least two distinct friend conversation IDs, excluding the creator. Mutual groups accept at most seven guests. Creator-distributed groups accept as many IDs as fit in one 8 MiB IPC frame. The helper rejects duplicate IDs. Large groups still require one encrypted copy per recipient and remain subject to local processing, storage, connection and relay limits. Each profile can store up to 128 groups, with at most eight unanswered invitations from one creator.

The trimmed title needs 1–80 Unicode scalar values. Control and formatting characters are refused. Text must contain a non-whitespace character and fit in 4,096 UTF-8 bytes. Use a fresh random `client_token` of 16–64 UTF-16 code units for each creation or send. Keep the same token across retries of that action. Group IDs and local message IDs are 32 lowercase hex digits. Times are Unix seconds.

### Snapshots

The `groups` array is sorted by latest local activity. Each row contains `group_id`, `title`, `state`, `member_count`, `can_send`, `preview` and `updated_at`. Creator-distributed rows add `distribution` set to `"owner"`, `is_creator` and `creator_name`. The creator also sees `joined_count`. Both counts include the creator. The member count includes all invitees, even those who declined.

A conversation includes those fields at its root and the following additional data.

* `members` entries have `name`, `conversation_id`, `self`, `creator`, `joined` and `declined`. The local conversation ID is `you`. In a creator-distributed group the creator also sees `needs_update` set to `true` on a member whose invitation waits because one of their devices said that its app is too old (§ Device eligibility); show "Needs to update SZ Chat first" there in place of waiting. It is left out otherwise, also when nothing is known, and it goes once they have updated or answered. The creator gets the first 500 members. While `has_more_members` is true, request `group_members` with the previous `member_offset` plus the length of that page. Guests only see themselves and the creator. Mutual groups show the entire roster.
* `messages` entries have `message_id`, `text`, `sender`, `sender_conversation_id`, `outgoing`, `sent_at` and `state`. Messages follow local arrival order. For forwarded messages the local ID may differ across recipients. A guest sees another guest's signed alias plus an eight-digit hexadecimal label derived from their public key and group. The corresponding `member-` identifier is for display only. It cannot route a direct message. Never use an alias or short label for authentication.
* `has_earlier` enables an older page of 50 messages. Snapshots contain at most 300 messages. Older pages slide the window back. When `has_later` is true, a new subscription returns to the newest page.

Offer the two decision buttons only for `invited`. Show `waiting` while the required decisions or receipts are pending. Enable the composer only for `active` with `can_send` true. A guest who declines sees `declined`. Losing the required friendship, a key under review or a failed join can make a group `unavailable`.

Incoming messages are `received`. Outgoing messages remain `queued` during distribution and pending receipts. A guest's `accepted_by_owner` confirms that the creator has stored the post and accepted responsibility for forwarding it. Other guests may still be offline or unreachable. The creator's own posts and mutual posts become `delivered` once all targeted recipients acknowledge storage. A failed copy marks that outgoing message `failed`. Receipts make no claim that anyone read the text.

## Device eligibility

A person takes part with all their devices when every one of them, and every one of the others' in question, has a library that knows this: the one of SZ Chat for Android 44, for Mac 43 and for iPhone 29, or a later one. Libraries before it take only people whose original device is their sole one, and send the others nothing. A person with one device can be in a group with people of any version who have one too.

A device tells friends in its STATUS that all devices of its person take it (`GROUP_DEVICES`), as a digest of which they are. In a creator-distributed group the creator tells the members whether everybody does. Helpers check locally verified device records on each hop, and recipients verify the arriving device independently. A removed device reads what it has and sends nothing.

Somebody with one device can invite anyone. Who cannot take part yet gets the invitation once their devices are up to date; until then the creator sees them as waiting. `needs_update` on that member says that an update is what it waits for. It is set only when it is certain: one of their current devices named an app release before Android 44 in its STATUS (`SZCHAT_RELEASE`). Apps that name none, such as the iPhone's, leave it out.

Actions that are not possible for that reason return `group_needs_update`. Affected group snapshots show `state` set to `unavailable`, `can_send` false and `unavailable_reason` set to `group_needs_update` unless already declined. Previous history remains readable. The helper rechecks each queued copy before live transmission and mailbox upload. Previously transmitted copies cannot be recalled. One-to-one messaging and files do not depend on any of this.

## Distribution and recovery

The helper commits each local event, its first 128 per-friend jobs and any remaining distribution cursor together in SQLite. The first invitations go to the people chosen then. Each post pins the end of the joined audience at commit. The creator stores signed text once and expands a compact database reference into the full signed message before live transmission or sealing a mailbox copy.

The service checks for unfinished work on startup and after actions that enqueue recipients. It advances one page of at most 128 recipients per 10 ms deadline, yielding between pages. Each page and cursor update commit together. Store failures trigger exponential retry delays from half a second to 32 seconds. Active links get coalesced wakeups. A callback services at most four links and checks a 3 ms time budget between links. During a long distribution the helper coalesces view, discovery and mailbox refreshes at two-second intervals and on completion. Scheduling limits are independent of the time required to validate and save the original roster.

Deleting a direct chat leaves group messages alone. Deleting all history erases group text and retires outstanding text jobs while retaining membership and replay identifiers. Replays deduplicate on group, authenticated author and original message ID, including after restart.

## Wire format

Live group frames require authenticated IK links with bit 14 negotiated by both sides. Creator-distributed events additionally require bit 16. A `MESSAGE` carries the normal 16-byte transport ID, millisecond timestamp and tag 60 holding a bounded UTF-8 JSON array. The mailbox seals the same frame independently for each recipient. A relay sees ordinary per-recipient addressing and traffic metadata. Group title, roster, group ID, event kind, signature and text stay inside the encrypted frame.

| Event | Array fields in order |
| --- | --- |
| Creator invitation | 2, `invite`, random nonce matching frame ID, title, count including creator |
| Creator decision | 2, `join` or `decline`, group ID |
| Creator-distributed post | 2, `text`, group ID, original message ID, hex author identity, profile alias, text, hex signature |
| Mutual invitation | 1, `invite`, random nonce matching frame ID, title, array of hex root identities with creator first and the rest sorted |
| Mutual decision | 1, `join` or `decline`, group ID |
| Mutual message | 1, `text`, group ID, text |

For version 2 the group ID is the first 16 bytes of SHA-256 over the ASCII domain `SZFriends creator group v2`, a zero byte, the creator's raw public identity and the compact UTF-8 invitation array encoded by serde_json. Only the creator stores the full roster. A post uses the existing Friends identity signature over the compact array of the first seven fields with domain `SZFriends group post v2` followed by a zero byte. Each recipient verifies the signature. The creator uses a fresh transport ID when forwarding, preserving the signed body. A successful live receipt requires tag 60 containing byte 1. A generic ACK cannot settle a version 2 job.

For version 1 the ID uses the ASCII domain `SZFriends group invitation v1`, a zero byte and the compact invitation array, which includes the creator and roster. Decisions can arrive ahead of an invitation on another link. The store bounds early decisions at 16 per friend and 128 total and checks them against the eventual invitation. They never create visible groups. Up to 32 early messages from joined participants can stay hidden until unanimous consent. Declining removes them.

In both versions only a creator can invite and a participant decides only for itself. Authentication uses the verified mailbox device or live session and the sender's authenticated device chain. A live ACK with tag 60 containing byte 0 refuses the matching group job on that session. Temporary storage errors leave jobs retryable.

## Local verification

Run from `apps/pdf/portable/friends/core-rs` with the local Node relay dependencies installed.

```sh
cargo test --locked -p szfriends-core --test store_flows --test intents --test session_fast_transfers
SZFRIENDS_HOST_SERVER_DIR="$(cd ../../server/friends && pwd)" cargo test --locked -p szfriends-helper --test groups -- --test-threads=1 --include-ignored
```

The helper tests use isolated test homes, private loopback links and a local relay. Offline tests start one participant at a time. The distribution test uses 521 synthetic contacts to exercise pagination, restart, transaction failure and recovery.

## Delivery history

Use `message_info` with a group ID and the local `history_id` as `message_id`. Direct chats use a conversation ID and item ID. Read the recorded route on demand. Presence and current connections cannot reconstruct a past delivery. A direct link is one hop. Messages sent to multiple people summarize acknowledged paths. Inconsistent counts produce an unknown total. A file records the offer.

After validating a post, compare the author's key with the authenticated peer locally. For a forwarded post, return only the locally observed transport and a forwarded flag. Leave the total count unknown. Clients discard the retired MESSAGE tag 61 from older senders. Encoders reject it, including on mailbox and radio paths.

The debug preference defaults to off. Both modes return the same closed set of delivery facts. No names, keys, addresses, pseudonyms or earlier links are included in Message Info. During upgrade, migrate recognized local transport classes, drop legacy node records and discard combined counts for forwarded posts.

## Muting

`set_muted` for `group:<gid>` (service/groups.rs `mute_group`) keeps a mark `lm/` + 40 hex digits of SHA-256 of `group`, a zero byte and the group's ID, with a time that is odd while muted: the same mark a friend's chat has
(`store/linked.rs`), so an older device of the person carries it on without knowing it. `mailbox/quiet.rs` names a waiting item's group under the sender's presence secret; a muted group is named with every member, so
the host wakes no device for it. The group itself never hears of it.

## Photos, files and voice messages

Only in groups their creator distributes (`store/groups/files.rs`, `service/group_files.rs`).

- **Who takes them.** Each device keeps a level per device in `group_level` (4: files), tells the person's others by the setting `gd/l/<device>`, and friends by STATUS inner field 16, one byte, the lowest level among the
  person's devices. It counts only next to a field 15 that names just the devices this one knows of that friend. A person whose every device has level 4 takes files; levels only go up.
  A device has the level only once an app there announced `groups.files` in its hello (kept as `group_app` in `sync_state`). Library 57 told 2 whatever its app could show, so 2 counts as nothing.
- **The post.** A file is an ordinary signed text post, whose words say in an earlier app what was sent ("the caption", an empty line, "Photo. To receive files in groups, update SZ Chat on all your devices."), and a second part:
  `[2,"file",gid,post,media,signature]`. `media` is a JSON text `{id, kind, name, size, digest, caption?, ms?, album?: [id, index], sides?: [width, height]}`; the signature, by the device that signed the post, is over
  the JSON array `[gid, mid, name of the author in the post, media]` under the domain `SZFriends group file v1` and a zero byte. Which of the two forms goes is decided per recipient when the entry leaves (`files::dressed`). Unknown keys in `media` are ignored.
  The person's other devices get both strings as `file` in `gd/h/…`.
- **The bytes** go as ordinary offers, between the author and the creator and between the creator and a member, so live and through the mailbox like any file. The offer has frame field 65, the file's ID and the group's (16 bytes each),
  and is sent only to people of level 4 who are in the group; otherwise its entry waits. `group_transfers` names these transfers: they are in no private chat, in no list of received files, in no notification and not in the sync of transfers.
- **Without being asked for:** photos and voice messages up to 10 MB go from the author to the creator, and on to everybody in groups of up to 32 people. Anything else is asked for with `[2,"fetch",gid,file]`, which goes to the creator (from
  the creator: to the author). A member's request for a file the creator has not got makes the creator ask the author. An offer is taken only from the creator or the author, and only if its size and digest are those in `media`; it may come up to three days before its post.
- **Where it is.** `received/groups/<file id>/<name>` in the state directory, also on the author's device, whose original stays where it is. When it is here and the person has more devices, a record under an ID of its own (`copy`), in the person's own chat but without a
  message, lets the others copy it with the ordinary device files. Taking the message back, or deleting it here, deletes the folder, the record and what is on its way.

## Leaving, adding, removing, ending

Only in groups their creator distributes (`store/groups/members.rs`, `service/group_members.rs`), between apps of level 5 (see above).

- **Rounds.** Each invitation has a number, its round: the milliseconds when it was made, always above every round known for that person. It orders invitations and is never compared with a clock, except that one more than a day ahead waits. The
  invitation a group was made with is round 0. The creator says `in` and `out`, the person `joined`, `declined` or `left`, each of a round. These words are only ever added (`group_words`, with the device that said each and when it came), so
  order and repeats don't matter. Somebody is in who joined the newest round and is not out of it; out is final for its round. `group_members.answer` follows from that. The creator's `ended` is once and for all.
- **Events.** `[2,"add",gid,round,title,count,first]`, `[2,"out",gid,round]` and `[2,"ended",gid]` from the creator; `[2,"join"|"decline"|"leave",gid,round]` to the creator. `first` is the invitation the group was made with, whose digest the
  group's ID is; null where no device of the creator's has it any more. An answer of three fields is about round 0 or the newest round that went as `first`.
  `[2,"members",gid,outs,count,line,who,alias,round,ms]` tells everybody in how many there are and who joined, left or was removed; `who` is a digest of the group and the person's key, `alias` what that person calls themselves.
- **Out.** In one transaction, on every device of the creator's that hears of it: what waits for the person goes, except that they are out; files on their way to them stop; their place in `group_audience` is emptied and never used again, so somebody added again gets
  a new one behind everything written in between. What they write is refused, also later under a new round, and they are told once more. Nothing can take back what they have, or what lies complete at the host.
- **The creator's other devices.** The words go to them as `gd/w/<gid>/<digest of the person, the word, its round and the device that said it>`. Members send their messages as `[2,"after",gid,[[device,outs],…],event]` with how many removals each of the creator's devices told them of. One that has heard of fewer
  passes nothing on and answers no, so it comes again. A device that was away holds the messages of its groups for up to five seconds, until it had news from another of the person's devices. One that hears of a removal from nobody can still pass on
  what it wrote itself.
- **Earlier apps** know only `first`, once: they can be asked in if they never were in the group, and removed. Then, and when the group ends, they get an ordinary message that says so. They have to update before they can be added again.
- Groups of friends without `distribution` keep the people who agreed to them.

## Mentions

(`store/groups/mentions.rs`, capability `groups.mention`.) Who is meant is in the ID of the message or edit: the 16 bytes its author picks and signs (`[2,"text",group,id,…]`, `[2,"change",group,id,…]`; without distribution the frame's ID).
From the top: 32 random bits; 12 check bits; 3 bits, how many people (1–7); 81 bits, divided evenly among them, the rest zero. With H(what, random, x) = SHA-256("SZFriends group mention v1\0" ‖ what ‖ random ‖ x), first bits first:
the check is H("check", random, group ID as text ‖ the last 84 bits as 16 bytes), a person's bits are H("who", random, SHA-256("SZFriends group member v1\0" ‖ group ID as text ‖ their key)). An ID whose check does not fit mentions nobody, and neither does a message without "@" outside quotes and addresses.
The list: `[2,"people",group,[[who,label,alias,here,time],…]]`, at most 40 rows, from the creator to people who told 6 (`GROUP_LEVEL`): `who` is that last hash, `label` the end of `member-…`, `here` 0 once they are gone; the newest `time` counts. The person's devices tell each other as `gd/p/<group>/<first digit of who>`.
