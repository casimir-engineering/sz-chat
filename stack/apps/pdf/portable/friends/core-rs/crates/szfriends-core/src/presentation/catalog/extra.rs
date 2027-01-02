//! The English catalog: mentions (`SZFriendsCatalogMentions.m`), links (`SZFriendsCatalogLinks.m`) and joining a
//! profile from a new computer (`SZFriendsCatalogJoin.m`). A stranger named in a mention is always called by the name
//! the sender wrote, never by an ID. Joining has two readers: the person on a computer that already has the profile,
//! and the same person on the new computer.

pub(super) const MENTIONS: &[(&str, &str)] = &[
    // A mention's tooltip: who this is to the reader, before they click.
    ("mention.tooltip.friend", "Open your chat with {first}"),
    ("mention.tooltip.stranger", "{name} isn’t your friend yet"),
    ("mention.tooltip.requested", "You asked {name} to be friends"),
    ("mention.tooltip.asked", "{name} wants to be friends"),
    ("mention.tooltip.blocked", "You blocked {name}"),
    ("mention.tooltip.moved", "This link no longer matches {name}"),
    // The card a click on a stranger's mention opens: their name, their ID, and what the reader can do.
    ("mention.card.id", "Friends ID {id}"),
    ("mention.card.requested", "Request sent"),
    ("mention.card.asked", "Wants to be friends"),
    ("mention.card.blocked", "Blocked"),
    // The Friends host says the ID now belongs to another key: Add would reach someone else, so it is not offered.
    ("mention.card.moved", "This link no longer matches {name}: {id} belongs to someone else now."),
    ("mention.action.add", "Add"),
    // Under the @ picker, for the person writing: what the friend they are writing to can do with the name.
    (
        "mention.note",
        "{first} can click the name to open their chat with that person, or to add them if they aren’t friends yet.",
    ),
    ("composer.hint.mention", "to mention someone"),
    (
        "add_from_mention.sent",
        "Request sent to {name}. They get it when you’re near each other or both online. We’ll tell you when they \
         accept.",
    ),
    (
        "add_from_mention.sent.online",
        "Request sent to {name}. We’ll tell you when they accept.",
    ),
    ("error.mention_mismatch", "This link no longer matches that person, so no request was sent."),
    ("error.mention_mismatch.name", "This link no longer matches {name}, so no request was sent."),
];

pub(super) const LINKS: &[(&str, &str)] = &[
    // "Your links", in the profile.
    ("links.title", "Your links"),
    ("links.friend.label", "Your friend link"),
    (
        "links.friend.note",
        "Whoever opens it can add you without waiting for you to accept. Reset it if it reached someone it shouldn’t \
         have.",
    ),
    ("links.friend.reset", "Reset link"),
    ("links.friend.reset.confirm.title", "Reset your friend link?"),
    ("links.friend.reset.confirm.body", "The link you shared stops working. Friends you already have stay friends."),
    ("links.friend.reset.confirm.button", "Reset link"),
    ("links.downloads.label", "Download links"),
    ("links.downloads.empty", "Download links you copy show here, with how many times each was downloaded."),
    ("links.downloads.none", "No downloads yet"),
    ("links.downloads.count.one", "1 download"),
    ("links.downloads.count.other", "{count} downloads"),
    ("links.expires.today", "Expires today"),
    ("links.expires.tomorrow", "Expires tomorrow"),
    ("links.expires.days.one", "Expires in 1 day"),
    ("links.expires.days.other", "Expires in {count} days"),
    ("links.revoke", "Revoke"),
    // The card a link opens on.
    ("link.friend.title", "Add {name}?"),
    ("link.friend.subtitle", "Friends ID {id}"),
    ("link.friend.note", "{name} made this link, so you’ll be friends as soon as your request reaches {name}."),
    ("link.friend.already", "You’re already friends with {name}"),
    ("link.friend.add", "Add"),
    ("link.download.title", "Download this file?"),
    (
        "link.download.note",
        "It comes straight from the computer of the person who shared it, while {apps} is open there.",
    ),
    ("link.download.action", "Download"),
    // After pressing.
    (
        "link.request_sent",
        "Request sent to {name}. They get it when you’re near each other or both online, and then you’re friends.",
    ),
    (
        "link.request_sent.online",
        "Request sent to {name}. You’re friends as soon as it reaches them.",
    ),
    ("link.receiving", "Receiving {file} from {name}. You’ll find it in your chat with {first} once it arrives."),
    ("link.receiving.anonymous", "Receiving {file}. You’ll find it in Friends once it arrives."),
    ("link.receiving.anonymous.one_app", "Receiving {file}. You’ll find it in {apps} once it arrives."),
    ("link.made", "Download link copied. It works until {date}, whenever this computer is on with {apps} open."),
    // History and rows.
    ("event.received_through_link", "Sent you {file} through a link"),
    ("event.added_through_your_link", "Added through your link"),
    ("event.added_through_their_link", "Added through {first}’s link"),
    ("composer.note.link_contact", "Add {first} as a friend to send messages."),
    ("transfer.action.add", "Add {first}"),
    // Errors of the link intents.
    ("error.not_found.link", "This link no longer works. Ask for a new one."),
    ("error.invalid_field.payload", "This link isn’t complete. Copy the whole link and open it again."),
    (
        "error.link_offline",
        "The computer this file comes from isn’t online right now. It can send the file while {apps} is open there.",
    ),
    ("error.link_changed", "The file changed after this link was made. Ask for a new link."),
    ("error.link_failed", "The file couldn’t be received. Try again."),
    ("error.too_many_links", "You have 50 download links already. Revoke one to make another."),
    // Errors of browsing and copying a friend's shared folders (ADR 0029).
    ("error.friend_offline", "Can’t reach {name} right now. Try again when they’re nearby or online."),
    ("error.friend_unsupported", "{name} needs to update their app before you can see their shared folders."),
    // The person's stickers.
    ("error.limit.stickers", "You can keep up to 200 stickers. Remove one to add another."),
    ("error.limit.sticker_space", "Your stickers take up all the space there is for them. Remove one to add another."),
    // Folders of chats.
    ("error.folder_loop", "A folder can’t go into itself or into a folder inside it."),
    ("error.name_taken", "You already have a folder called “{name}”. Choose another name."),
    ("error.too_many_files.path", "This folder has too many files to copy at once. Copy its folders one by one."),
];

pub(super) const JOIN: &[(&str, &str)] = &[
    // The row on the person's other computers.
    ("join.row.title", "{device} wants to join your profile"),
    ("join.row.subtitle", "{system} · Approve only if you’re setting it up now"),
    ("join.row.approve", "Approve"),
    ("join.row.deny", "Deny"),
    ("join.row.deny.arm", "Deny?"),
    ("join.row.deny.arm.accessibility", "Click again to deny {device}"),
    ("join.row.accessibility", "{device} wants to join your profile, {system}"),
    ("join.row.approved.title", "Type this code on {device}"),
    ("join.row.approved.subtitle", "{system} · Waiting for the code"),
    ("join.row.approved.note", "It works until {time}. Type it only on {device}, and never send it to anyone."),
    ("join.row.approved.cancel", "Cancel"),
    ("join.row.approved.accessibility", "Type the code {code} on {device}. It works until {time}."),
    // The new computer.
    ("join.title", "Use your existing profile"),
    (
        "join.idle.message",
        "Type the Friends ID you use on your other computer or phone. You’ll approve this computer there.",
    ),
    ("join.idle.placeholder", "Friends ID"),
    ("join.idle.button", "Continue"),
    ("join.waiting.title", "Approve this computer"),
    (
        "join.waiting.message",
        "On your computer or phone that uses {id}, open Friends in {apps} and choose Approve. Then type the code it \
         shows.",
    ),
    (
        "join.waiting.message.one_app",
        "On your computer or phone that uses {id}, open {apps} and choose Approve. Then type the code it shows.",
    ),
    ("join.code.placeholder", "8-digit code"),
    ("join.code.button", "Join"),
    ("join.checking.message", "Checking the code with your other computer or phone…"),
    ("join.wrong_code", "That code didn’t match. Check the code on your other computer or phone and type it again."),
    ("join.not_reached", "Your other computer or phone didn’t answer. Open {apps} there, and type the code again."),
    ("join.denied.title", "This computer wasn’t approved"),
    ("join.denied.message", "Your other computer or phone chose Deny. Start again if you meant to approve it."),
    ("join.expired.title", "The code expired"),
    ("join.expired.message", "A code works for 5 minutes. Start again to get a new one."),
    ("join.too_many.title", "Too many wrong codes"),
    ("join.too_many.message", "After three wrong codes, the code stops working. Start again to get a new one."),
    ("join.start_again", "Start again"),
    ("join.cancel", "Cancel"),
    ("join.joined.title", "This computer now uses your profile"),
    (
        "join.joined.message",
        "Your friends and chats arrive from your other computers and phones while they’re nearby or online.",
    ),
    (
        "join.unavailable.message",
        "You already have friends here. To use your existing profile instead, choose Use my existing profile… in \
         Settings.",
    ),
    // Offering it, in Settings and on the list of a computer with nothing else on it yet. The reader set up Friends
    // somewhere else first and wonders how to get those friends and chats here; joining replaces what this computer
    // has, so when it has anything to lose the confirmation says what goes. {id} is this computer's own ID.
    ("join.offer.action", "Use my existing profile…"),
    ("join.offer.note", "Already use Friends on another computer or phone? Bring your friends and chats from it here."),
    (
        "join.offer.note.one_app",
        "Already use {apps} on another computer or phone? Bring your friends and chats from it here.",
    ),
    ("settings.join.label", "Your existing profile"),
    ("join.offer.confirm.title", "Use your existing profile here?"),
    (
        "join.offer.confirm.body",
        "This computer’s own ID, {id}, and its friends and chats are deleted from this computer. Then you type your \
         ID from your other computer or phone, approve there, and your friends and chats come here. Files you \
         received stay where they were saved.",
    ),
    (
        "join.offer.confirm.body.assistant",
        "This computer’s own ID, {id}, and its friends and chats are deleted from this computer. Then you type your \
         ID from your other computer or phone, approve there, and your friends and chats come here. Files you \
         received stay where they were saved. AI chat answers that quoted your conversations stay in Chats until you \
         delete them there.",
    ),
    // Added to it when this profile is in groups. {groups} is their titles.
    (
        "join.offer.confirm.groups",
        "You’ll no longer be in the groups you joined here. To join them with your existing profile, ask for a new \
         invitation.",
    ),
    ("join.offer.confirm.groups.made.one", "The group you created, {groups}, ends for everyone in it."),
    ("join.offer.confirm.groups.made.many", "The groups you created, {groups}, end for everyone in them."),
    ("join.offer.confirm.groups.two", "{first} and {last}"),
    ("join.offer.confirm.groups.more", "{first} and {count} more"),
    ("join.offer.confirm.button", "Delete and Continue"),
    // A phone or tablet (`files.share`) says "this device" where a computer says "this computer". Only the portable
    // core serves one.
    (
        "join.idle.message.phone",
        "Type the Friends ID you use on your other computer or phone. You’ll approve this device there.",
    ),
    ("join.waiting.title.phone", "Approve this device"),
    ("join.denied.title.phone", "This device wasn’t approved"),
    ("join.joined.title.phone", "This device now uses your profile"),
    (
        "join.offer.confirm.body.phone",
        "This device’s own ID, {id}, and its friends and chats are deleted from this device. Then you type your ID \
         from your other computer or phone, approve there, and your friends and chats come here. Files you received \
         stay where they were saved.",
    ),
    (
        "join.offer.confirm.body.assistant.phone",
        "This device’s own ID, {id}, and its friends and chats are deleted from this device. Then you type your ID \
         from your other computer or phone, approve there, and your friends and chats come here. Files you received \
         stay where they were saved. AI chat answers that quoted your conversations stay in Chats until you delete \
         them there.",
    ),
    // Replies.
    ("error.not_found.join", "This request is no longer waiting. The other computer may have started again."),
    (
        "error.not_allowed.join",
        "You already have friends here. To use your existing profile instead, choose Use my existing profile… in \
         Settings.",
    ),
    ("error.invalid_field.code", "Type the 8 digits your other computer or phone shows."),
    // Conversations of a linked app. A message there is "Sent" once the app has sent it.
    ("linked.status.delivered", "Sent"),
    ("linked.status.failed", "Not sent"),
    ("linked.withdrawal.requested", "Cancellation requested"),
    ("linked.withdrawal.unconfirmed", "Cancellation unconfirmed"),
    ("linked.transfer.get", "Download"),
    ("linked.transfer.failed", "Couldn’t download this"),
    ("linked.transfer.gone", "No longer available"),
    ("linked.transfer.too_big", "Too big to load here. Open it in {app}."),
    ("linked.older", "Any older messages aren’t here yet."),
    ("composer.note.waiting", "Not sent yet. It will be sent when {first} is nearby with {apps} open."),
    ("composer.note.waiting.online", "Not sent yet. It will be sent when {first} is online or nearby."),
    ("composer.note.waiting.cut_off", "Not sent yet. It will be sent as soon as you’re connected."),
    ("linked.recalled.in", "{first} deleted a message"),
    ("linked.recalled.out", "You deleted a message"),
    ("event.recalled.in", "{first} deleted a message"),
    ("event.recalled.out", "You deleted a message"),
    ("linked.no_name", "No name"),
    ("linked.feedback", "Feedback"),
    ("linked.recall", "Delete for everyone"),
    ("recall.confirm.title", "Delete for everyone?"),
    ("recall.confirm.body", "It disappears from the chat for everyone."),
    ("recall.confirm.body.file", "It disappears from the chat for everyone. Anyone who saved it keeps their copy."),
    ("recall.confirm.button", "Delete"),
    ("linked.edit", "Edit"),
    ("resend.confirm.title", "Send it as a new message?"),
    (
        "resend.confirm.body",
        "Your message is taken back and the changed text is sent as a new one. Others can see that a message was taken back.",
    ),
    ("resend.confirm.button", "Send"),
    ("linked.said.photo", "Photo"),
    ("linked.said.sticker", "Sticker"),
    ("file.sticker", "a sticker"),
    ("linked.said.video", "Video"),
    ("linked.said.voice", "Voice message"),
    // In place of a voice message's file name: "Sent you a voice message".
    ("file.voice", "a voice message"),
    // In the chat list, in a notification and read aloud.
    ("linked.said.card.link", "Link: {title}"),
    ("linked.said.card.place", "Place: {title}"),
    ("linked.said.card.contact", "Contact: {title}"),
    // Below a shared link, place or mini app.
    ("linked.card.open", "Open in {app}"),
    ("linked.card.open.app", "Open {app}"),
    ("linked.card.open.failed", "Couldn’t open {app} on this device."),
    ("linked.card.get", "Get link"),
    ("linked.card.asking", "Getting the link…"),
    ("linked.card.failed", "Couldn’t get the link. Try again."),
    ("linked.card.none", "The link isn’t available here. Open this message in {app}."),
    // On the empty picture that stands for one that didn’t come.
    ("linked.coming.failed", "Couldn’t load"),
    ("linked.coming.again", "Try again"),
    ("linked.coming.rest", "Loading the rest…"),
    ("linked.coming.rest_there", "Read the rest in {app}."),
    ("linked.coming.away", "{app} can’t be reached right now. Try again later."),
    // On somebody's profile, after the app was asked for a chat with them.
    ("linked.import.computer", "Your computer"),
    ("linked.import.server", "Your server"),
    ("linked.import.phone.this", "This phone"),
    ("linked.import.phone.your", "Your phone"),
    ("linked.import.phone.other", "The other phone"),
    ("linked.import.ended.title", "Does {app} say it is finished?"),
    ("linked.import.ended", "{Phone} has stopped sending. Tap to answer."),
    ("linked.import.expired.title", "That took too long"),
    ("linked.import.expired", "No older messages were copied. Tap to start again."),
    ("linked.import.nothing.title", "No older messages came"),
    ("linked.import.nothing", "See in {app} that you chose a chat, then start again."),
    ("linked.import.first.title", "It works"),
    ("linked.import.first", "The newest messages of your first chat are here."),
    ("linked.import.done.title", "Messages from your phone are here"),
    ("linked.import.done", "The newest ones are in your {app} chats."),
    ("linked.import.done.chat", "The newest messages of your chat with {chat} are here."),
    ("linked.import.done.one", "The newest messages of one chat are here."),
    ("linked.import.done.many", "The newest messages of {n} chats are here."),
    ("linked.import.stopped.title", "The copying has stopped"),
    ("linked.import.stopped.unknown", "Tap to start again."),
    ("linked.import.stopped.phone_network", "{Phone} left the Wi-Fi. Tap to start again."),
    ("linked.import.stopped.hotspot", "The hotspot went off, or your computer left it. Tap to start again."),
    ("linked.import.stopped.computer_network", "{Place} is on another network now. Tap to start again."),
    ("linked.import.stopped.computer_slept", "{Place} went to sleep or offline. Tap to start again."),
    ("linked.import.stopped.computer_vpn", "{Place} has a VPN on that keeps your phone out. Tap to start again."),
    ("linked.import.full.title", "{Place} is full"),
    ("linked.import.full", "New {app} messages wait until there is room. Make room on it."),
    ("linked.import.room.title", "{Place} is getting full"),
    ("linked.import.room", "Less than {n} GB are left. Make room on it, or stop the copying in {app}."),
    ("linked.start.failed", "{app} couldn’t start this chat. Try again."),
    ("linked.start.gone", "{first} can’t be messaged on {app}."),
    ("linked.request.subtitle", "Wants to add you on {app}"),
    ("linked.request.footnote", "Once you accept, you can chat with {first} here and in {app}."),
    ("linked.request.failed.accept", "{app} couldn’t accept this request. Try again."),
    ("linked.request.failed.decline", "{app} couldn’t decline this request. Try again."),
    (
        "linked.request.failed.accept_unsure",
        "{app} may already have accepted this. Check there before you try again.",
    ),
    (
        "linked.request.failed.decline_unsure",
        "{app} may already have declined this. Check there before you try again.",
    ),
    // Adding a contact in a linked app: the page, and the request afterwards.
    ("linked.add.by.username", "Username"),
    ("linked.add.by.phone", "Phone number"),
    ("linked.add.searching", "Searching…"),
    ("linked.add.searching.text", "This can take up to a minute."),
    ("linked.add.found.contact", "{first} is already in your {app} contacts."),
    ("linked.add.found.asked", "You already sent {first} a request."),
    (
        "linked.add.found.unsure",
        "Your earlier request to {first} may have been sent. Look in {app} before you send another.",
    ),
    ("linked.add.found.me", "This is you."),
    ("linked.add.none", "Nobody found"),
    ("linked.add.none.username", "Check the spelling."),
    ("linked.add.none.phone", "Check the number and the country. Not everyone can be found by their number."),
    ("linked.add.nothing", "Nothing was sent"),
    ("linked.add.later.title", "You can’t search right now"),
    ("linked.add.later", "Try again later."),
    ("linked.add.later.search", "You can search again {moment}."),
    ("linked.add.later.search.now", "You can search again now."),
    ("linked.add.later.asked", "You can send requests again {moment}."),
    ("linked.add.later.asked.now", "You can send requests again now."),
    ("linked.add.needs_you.title", "{app} needs you first"),
    ("linked.add.needs_you.text", "What to do stands above your {app} chats."),
    ("linked.add.needs_you.search", "Then search again."),
    ("linked.add.needs_you.asked", "Then try again."),
    ("linked.add.refused.title", "This search isn’t possible here"),
    ("linked.add.refused.search", "Try it in {app} itself."),
    ("linked.add.refused.asked", "Try adding {first} in {app} itself."),
    ("linked.add.refused.words", "{app} says: “{words}”"),
    ("linked.add.offline", "{app} can’t be reached right now"),
    ("linked.add.offline.text", "See if its computer is on."),
    ("linked.add.no_answer", "No answer from {app}"),
    ("linked.add.no_answer.text", "Wait a minute, then try again."),
    ("linked.add.sending", "Sending…"),
    ("linked.add.waiting", "Request sent"),
    ("linked.add.waiting.text", "You can chat once {first} accepts."),
    ("linked.add.waiting.row", "Waiting for {first} to accept"),
    ("linked.add.added", "{first} is in your {app} contacts now"),
    ("linked.add.declined", "{first} didn’t accept"),
    ("linked.add.ran_out", "{first} didn’t answer"),
    ("linked.add.ran_out.text", "You can search for {first} again and ask once more."),
    (
        "linked.add.changed.text",
        "This time another name or picture came up. Search again, and check that it’s the right person.",
    ),
    ("linked.add.expired.text", "Search for {first} again."),
    ("linked.add.unsure", "Check in {app}"),
    (
        "linked.add.unsure.text",
        "Your request to {first} may have been sent. Look in {app} before you try again.",
    ),
    ("linked.add.own_greeting", "If you leave this empty, {app} sends its own greeting."),
    ("linked.add.send", "Send request"),
    ("linked.add.add", "Add"),
    ("linked.add.message", "Message"),
    ("linked.add.show", "Show me"),
    ("linked.add.remove", "Remove from list"),
    ("linked.add.remove.note", "{first} can still accept your request."),
    ("linked.add.accepted", "Accepted your request in {app}"),
];
