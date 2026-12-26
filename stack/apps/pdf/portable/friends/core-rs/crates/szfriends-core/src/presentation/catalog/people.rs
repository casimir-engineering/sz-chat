//! The English catalog, part two continued (`SZFriendsCatalogViews.m`): details, the profile, Settings, search and
//! reply error messages.

pub(super) const PEOPLE_AND_SETTINGS: &[(&str, &str)] = &[
    // Friend details
    ("verification.verified", "Verified"),
    ("verification.verified_on", "Verified: you compared codes {day}"),
    ("verification.unverified", "Not verified"),
    ("verification.codes_match", "The codes match"),
    (
        "verification.body.compare",
        "Check that {first}’s screen shows the same code. If it does, you know you’re talking to {first}.",
    ),
    (
        "verification.body.later",
        "Compare codes the next time you’re both online or nearby to be sure this is really {first}.",
    ),
    (
        "verification.body.friend",
        "Compare this code with {first} in person or by phone: {first} finds it in your details. If both are the same, \
         this is really {first}. You both need the latest version of {apps} to see the same code.",
    ),
    (
        "verification.body.none",
        "There’s no code to compare right now. To be sure this is really {first}, ask them in person or by phone.",
    ),
    ("verification.body.verified", "If {first} wants to compare too, this is the code."),
    // Comparing by scan and by three words. Nobody reads of keys here: only who they are talking to.
    ("compare.checked", "Checked {moment}"),
    ("compare.checked.before", "Checked"),
    ("compare.unchecked", "Not checked yet"),
    (
        "compare.how",
        "Be sure this is really {first}. When you’re together, scan {first}’s QR code. Or compare three words on a call \
         where you know their voice.",
    ),
    (
        "compare.warning.scan",
        "The code you scanned doesn’t belong to the {first} you’re chatting with here. Somebody else may be reading this \
         chat, so don’t send anything private.",
    ),
    (
        "compare.warning.words",
        "Your words and {first}’s were different. Somebody else may be reading this chat, so don’t send anything \
         private until you’ve scanned {first}’s QR code in person.",
    ),
    ("compare.waiting", "{first} wants to compare three words with you"),
    ("compare.waiting.action", "Compare"),
    ("compare.words.waiting.title", "Waiting for {first}"),
    ("compare.words.waiting.text", "Ask {first} to open your contact page in SZ Chat and choose Compare."),
    ("compare.words.words.title", "Does {first} see the same three words?"),
    (
        "compare.words.words.text",
        "Same words, same order. Compare them in person, or on a call where you know {first}’s voice. Not in a chat.",
    ),
    ("compare.words.yes", "The same"),
    ("compare.words.no", "Different"),
    ("compare.words.again", "New words"),
    ("compare.words.same.title", "This is really {first}"),
    ("compare.words.same.text", "If {first} chooses “The same” too, both of you are checked."),
    ("compare.words.different_once.title", "Compare once more"),
    (
        "compare.words.different_once.text",
        "You may have looked at different words. Both of you choose New words, then compare again.",
    ),
    ("compare.words.different.title", "Something is wrong"),
    (
        "compare.words.different.text",
        "Somebody else may be reading what you and {first} write. Don’t send anything private until you’ve scanned \
         {first}’s QR code in person.",
    ),
    ("compare.words.they_say_different.title", "{first} sees different words"),
    ("compare.words.they_say_different.text", "Both of you choose New words, then compare again."),
    ("compare.words.ended.title", "Start again"),
    ("compare.words.ended.text", "Both of you choose New words, and stay on this page until you’ve compared."),
    ("compare.words.rest.title", "Try again in a few minutes"),
    ("compare.words.rest.text", "Or scan {first}’s QR code when you’re together."),
    ("compare.words.unavailable.title", "You can’t compare right now"),
    ("compare.words.unavailable.text", "Try again once you and {first} are both online."),
    ("compare.scan.asks.title", "Did {first} just scan your code?"),
    ("compare.scan.asks.text", "Say yes only if you saw {first} do it."),
    ("compare.scan.asks.yes", "Yes"),
    ("compare.scan.asks.no", "No"),
    ("compare.scan.checked.title", "This is really {first}"),
    ("compare.scan.checked.text", "{first}’s device hasn’t confirmed this yet."),
    ("compare.scan.confirmed.text", "{first}’s device confirms it."),
    (
        "compare.scan.again.text",
        "Scan {first}’s code once more, so that {first}’s device can confirm it. There’s a new one now.",
    ),
    ("compare.scan.own.title", "This is your own code"),
    ("compare.scan.other.title", "This is {other}’s code, not {first}’s"),
    ("compare.scan.other.text", "Ask {first} to open My QR code in SZ Chat, and scan that."),
    ("compare.scan.wrong.title", "This isn’t the {first} you’re chatting with"),
    (
        "compare.scan.wrong.text",
        "Somebody else may be reading this chat, so don’t send anything private here.",
    ),
    ("compare.scan.unavailable.title", "This can’t be checked right now"),
    ("compare.scan.unavailable.text", "Try again once you and {first} are both online."),
    ("compare.scan.friend.title", "This code can’t be used to check"),
    (
        "compare.scan.friend.text",
        "Scan it straight from {first}’s screen: My QR code in the latest SZ Chat. A picture of the code isn’t enough.",
    ),
    ("details.copy_id", "Copy {first}’s ID"),
    ("details.received.one", "Received from {first}: 1 file"),
    ("details.received.other", "Received from {first}: {count} files"),
    ("details.remove_note", "Takes {first} off your list. {first} can send you a new request."),
    // Remove, from a list row's menu or a friend's details: it takes the person off the list.
    ("menu.remove", "Remove"),
    ("remove.confirm.title", "Remove {first}?"),
    ("remove.confirm.title.request", "Cancel your request to {first}?"),
    (
        "remove.confirm.body.friend",
        "{first} leaves your list and isn’t told. Anything still waiting to go to {first} won’t be sent.",
    ),
    ("remove.confirm.body", "{first} leaves your list. Either of you can send a new request later."),
    ("remove.confirm.body.blocked", "{first} leaves your list and stays blocked."),
    ("remove.confirm.body.request", "{first} won’t get your request, and leaves your list."),
    ("remove.confirm.history", "Your chat history with {first} is kept unless you also delete it."),
    ("remove.confirm.option", "Also delete chat history"),
    ("remove.confirm.button", "Remove"),
    ("remove.confirm.keep", "Keep request"),
    ("details.block_note", "{first} can’t reach you or send requests until you unblock."),
    (
        "details.block_note.friend",
        "{first} can’t reach you or send requests until you unblock. This also ends your friendship.",
    ),
    ("details.unblock_note", "{first} can send you a friend request again, and you can send one too. Until one is accepted, you aren’t friends."),
    ("details.history.action", "Delete chat history…"),
    ("details.history.note", "Clears this chat on this computer."),
    ("details.history.note.friend", "Clears this chat on this computer. {first} stays your friend."),
    // A phone or tablet (`files.share`) says "this device" (presentation/join_offer.rs device_key).
    ("details.history.note.phone", "Clears this chat on this device."),
    ("details.history.note.friend.phone", "Clears this chat on this device. {first} stays your friend."),
    (
        "details.history.confirm.goes.phone",
        "Your messages and file history with {first} are deleted from this device, and anything still waiting to go \
         to {first} won’t be sent.",
    ),
    ("details.history.confirm.title", "Delete your chat history with {first}?"),
    // The question is these sentences in order: what goes, where the person stays, the files received, and, for
    // a host whose AI chat may read Friends chats (assistant.chats), the answers there that quoted this chat.
    (
        "details.history.confirm.goes",
        "Your messages and file history with {first} are deleted from this computer, and anything still waiting to go \
         to {first} won’t be sent.",
    ),
    ("details.history.confirm.stays.friend", "{first} stays your friend and keeps their own copy of the chat."),
    ("details.history.confirm.stays.blocked", "{first} stays blocked and keeps their own copy of the chat."),
    ("details.history.confirm.stays", "{first} keeps their own copy of the chat."),
    ("details.history.confirm.files", "Files you received stay where they were saved."),
    (
        "details.history.confirm.assistant",
        "AI chat answers that quoted this chat stay in Chats until you delete them there.",
    ),
    ("auto_accept.title", "Accept files from {first} automatically"),
    (
        "auto_accept.body",
        "Files from {first} download without asking. They’re saved where other received files go and never open by themselves.",
    ),
    ("key_change.title", "This may not be {first}"),
    (
        "key_change.body",
        "This normally doesn’t happen. Somebody else could be pretending to be {first}. Ask {first} another way, in \
         person or by phone, and compare the code shown here. Until you decide, nothing you write goes to {first}.",
    ),
    (
        "key_change.body.ask",
        "This normally doesn’t happen. Somebody else could be pretending to be {first}. Ask {first} another way, in \
         person or by phone, whether it’s really them. Until you decide, nothing you write goes to {first}.",
    ),
    ("key_change.accept", "Continue without comparing"),
    ("key_change.accept.ask", "Continue anyway"),
    ("key_change.confirm.title", "Continue without comparing?"),
    ("key_change.confirm.title.ask", "Continue anyway?"),
    ("key_change.confirm.body", "If somebody else is pretending to be {first}, they’ll get what you write here."),
    (
        "key_change.confirm.body.ask",
        "Ask {first} in person or by phone first. If somebody else is pretending to be {first}, they’ll get what you \
         write here.",
    ),
    ("key_change.confirm.button", "Continue"),
    // Profile
    ("profile.title", "Your profile and ID"),
    ("profile.name.label", "Name friends see"),
    ("profile.picture.choose", "Change picture…"),
    ("profile.picture.own", "Use your own picture…"),
    ("profile.id.label", "Your ID"),
    ("profile.add.label", "Add someone by ID"),
    ("profile.add.placeholder", "Their ID"),
    ("profile.add.button", "Send request"),
    ("profile.add.hint", "Two words, like amber\u{2011}falcon."),
    // Settings
    ("settings.name.label", "Your name"),
    ("settings.name.note", "The name your friends see."),
    ("settings.id.note", "People can add you with it."),
    ("settings.received.label", "Save received files to"),
    ("settings.received.note", ""),
    ("settings.received.note.fallback.downloads", "The last file couldn’t be saved here, so it went to Downloads."),
    (
        "settings.received.note.fallback.kept",
        "The last file couldn’t be saved here, so {app} kept it. Open it from its chat.",
    ),
    ("settings.received.change", "Change…"),
    ("settings.received.default", "Downloads"),
    ("settings.received.note.ios", "In the Files app, under On My iPhone."),
    ("error.received_folder.missing", "That folder can’t be found or opened. Choose another folder."),
    ("error.received_folder.not_allowed", "Files can’t be saved in that folder. Choose another folder."),
    ("settings.auto.label", "Accept every file automatically"),
    ("settings.auto.action", "Choose friends…"),
    ("settings.auto.note.some", "From {names}. Everyone else asks first."),
    ("settings.auto.note.only", "From {names}."),
    ("settings.auto.note.all", "From every friend."),
    ("settings.auto.note.none", "Off. Every file waits for you to accept it."),
    ("settings.auto.note.some.media", "Every file from {names}."),
    ("settings.auto.note.none.media", "Off for every friend."),
    (
        "privacy.question",
        "Let friends see when you’re typing, when you’ve read their messages and when you were last here? You’ll see the \
         same from friends who allow it too.",
    ),
    ("privacy.question.allow", "Allow"),
    ("privacy.question.choose", "Choose"),
    ("privacy.question.not_now", "Not now"),
    ("privacy.label", "What friends can see"),
    ("privacy.note", "What you switch off, you don’t see of your friends either."),
    ("privacy.read", "When you’ve read their messages"),
    ("privacy.read.note", "You also see when friends have read yours."),
    ("privacy.typing", "When you’re typing"),
    ("privacy.typing.note", "You also see when a friend is typing."),
    ("privacy.last_seen", "When you were last here"),
    ("privacy.last_seen.note", "You also see when friends were last here."),
    ("settings.media.label", "Photos and voice messages"),
    ("settings.media.note", "For chats with one friend; on Wi-Fi, videos too. In groups, always up to 10 MB."),
    ("settings.media.note.linked", "Photos from apps you linked follow these sizes too, up to 10 MB. In muted chats they come when you open the chat."),
    ("settings.media.mobile", "On mobile data"),
    ("settings.media.wifi", "On Wi-Fi"),
    ("settings.media.up_to", "Up to {size}"),
    ("settings.media.never", "Never"),
    ("settings.auto.note.no_friends", "Turn it on for a friend in their details."),
    ("settings.auto.others.one", "1 other"),
    ("settings.auto.others.other", "{count} others"),
    ("settings.history.label", "Conversation history"),
    ("settings.history.note", "Stored on this computer. Deleting it keeps your friends and the files you received."),
    ("settings.history.action", "Delete history…"),
    ("settings.history.confirm.title", "Delete all conversation history?"),
    (
        "settings.history.confirm.body",
        "Your messages and file history with every friend are deleted from this computer, and anything still waiting \
         to go won’t be sent. You keep your friends, and they keep their own copies of your chats. Files you received \
         stay where they were saved.",
    ),
    // Only for a host whose AI chat may read Friends chats (assistant.chats): answers there that quoted a friend
    // are the host's, not Friends', so deleting here leaves them, and saying nothing would be untrue from the
    // person's side (wave-4 security re-check).
    (
        "settings.history.confirm.body.assistant",
        "Your messages and file history with every friend are deleted from this computer, and anything still waiting \
         to go won’t be sent. You keep your friends, and they keep their own copies of your chats. Files you received \
         stay where they were saved. AI chat answers that quoted your chats stay in Chats until you delete them there.",
    ),
    ("settings.history.confirm.button", "Delete History"),
    ("settings.reset.label", "Start over"),
    // Settings' Nearby line: whether Friends can find people nearby, and what fixes it when it cannot.
    ("settings.nearby.label", "Nearby"),
    ("settings.nearby.note.identity", "Nearby starts once you reset Friends."),
    (
        "settings.nearby.note.not_asked",
        "Allow {app} to find people nearby. The first time, you’re asked whether it may use your local network and \
         Bluetooth.",
    ),
    (
        "settings.nearby.note.denied",
        "Local Network and Bluetooth access are off for {app}, so nobody nearby appears. Turn them on in System \
         Settings › Privacy & Security.",
    ),
    (
        "settings.nearby.note.network_denied",
        "Local Network access is off for {app}, so people on your Wi-Fi won’t appear. Turn it on in System Settings \
         › Privacy & Security.",
    ),
    (
        "settings.nearby.note.bluetooth_denied",
        "Bluetooth access is off for {app}, so people nearby without Wi-Fi won’t appear. Turn it on in System \
         Settings › Privacy & Security.",
    ),
    ("settings.nearby.note.wifi_off", "Wi-Fi is off. Turn it on to find people on your network and close by."),
    (
        "settings.nearby.note.radios_off",
        "Wi-Fi and Bluetooth are off. Turn on Wi-Fi to find people on your network and close by, or Bluetooth to find \
         people nearby without Wi-Fi.",
    ),
    ("settings.nearby.note.bluetooth_off", "Bluetooth is off. People nearby without Wi-Fi won’t appear."),
    ("settings.nearby.note.failed", "Nearby isn’t working right now."),
    (
        "settings.nearby.note.unsupported.network",
        "This computer can’t look for people on your network. {app} finds people nearby over Bluetooth.",
    ),
    (
        "settings.nearby.note.unsupported.bluetooth",
        "This computer can’t use Bluetooth. {app} finds people nearby on your network.",
    ),
    ("settings.nearby.note.unsupported.both", "{app} can’t find people nearby on this computer."),
    ("settings.nearby.note.ready", "{app} can find people nearby on your network and over Bluetooth."),
    ("settings.reset.note", "You get a new ID, and every friend has to add you again."),
    ("settings.reset.action", "Reset Friends…"),
    ("settings.reset.confirm.title", "Reset Friends?"),
    (
        "settings.reset.confirm.body",
        "This deletes your friends and conversations from this computer and gives you a new ID. Every friend has to \
         add you again. Files you received stay where they were saved.",
    ),
    (
        "settings.reset.confirm.body.assistant",
        "This deletes your friends and conversations from this computer and gives you a new ID. Every friend has to \
         add you again. Files you received stay where they were saved. AI chat answers that quoted your conversations stay \
         in Chats until you delete them there.",
    ),
    ("settings.reset.confirm.button", "Reset Friends"),
    // A phone or tablet (`files.share`): where history is kept and what deleting it removes, in its own words. Only
    // the portable core serves one.
    ("settings.history.note.phone", "Stored on this device. Deleting it keeps your friends and the files you received."),
    (
        "settings.history.note.devices.phone",
        "Stored on all your devices. Deleting it keeps your friends and the files you received.",
    ),
    (
        "settings.history.confirm.body.phone",
        "Your messages and file history with every friend are deleted from this device, and anything still waiting \
         to go won’t be sent. You keep your friends, and they keep their own copies of your chats. Files you received \
         stay where they were saved.",
    ),
    (
        "settings.history.confirm.body.assistant.phone",
        "Your messages and file history with every friend are deleted from this device, and anything still waiting \
         to go won’t be sent. You keep your friends, and they keep their own copies of your chats. Files you received \
         stay where they were saved. AI chat answers that quoted your chats stay in Chats until you delete them there.",
    ),
    (
        "settings.history.confirm.body.devices.phone",
        "Your messages and file history, with every friend and in You, are deleted from this device, and from your \
         other devices as soon as they connect. Anything still waiting to go won’t be sent. You keep your friends, \
         and they keep their own copies of your chats. Files you received stay where they were saved.",
    ),
    (
        "settings.history.confirm.body.assistant.devices.phone",
        "Your messages and file history, with every friend and in You, are deleted from this device, and from your \
         other devices as soon as they connect. Anything still waiting to go won’t be sent. You keep your friends, \
         and they keep their own copies of your chats. Files you received stay where they were saved. AI chat answers \
         that quoted your chats stay in Chats until you delete them there.",
    ),
    (
        "settings.reset.confirm.body.phone",
        "This deletes your friends and conversations from this device and gives you a new ID. Every friend has to \
         add you again. Files you received stay where they were saved.",
    ),
    (
        "settings.reset.confirm.body.assistant.phone",
        "This deletes your friends and conversations from this device and gives you a new ID. Every friend has to \
         add you again. Files you received stay where they were saved. AI chat answers that quoted your conversations \
         stay in Chats until you delete them there.",
    ),
    // Search
    ("search.sender.you", "You"),
    ("search.empty", "No messages or files match."),
];

pub(super) const ERRORS: &[(&str, &str)] = &[
    ("error.invalid_field.text", "This message is too long. Split it into shorter messages."),
    ("error.invalid_field.query", "Searches can be up to 200 characters."),
    ("error.not_found", "This isn’t here anymore."),
    ("error.not_allowed", "That can’t be done right now."),
    ("error.rate_limited", "Too many at once. Try again in a moment."),
    ("error.rate_limited.seconds", "Too many at once. Try again in {seconds} seconds."),
    (
        "error.identity_unavailable",
        "Friends can’t open your identity on this computer. Reset Friends in Settings to start again.",
    ),
    ("error.name_invalid", "Names can be 1 to 40 characters, without line breaks."),
    ("error.id_invalid", "That isn’t a Friends ID. IDs are two words, like amber\u{2011}falcon."),
    ("error.id_is_yours", "That’s your own ID."),
    ("error.already_friends", "You’re already friends."),
    ("error.already_friends.name", "{name} is already your friend."),
    ("error.blocked", "You blocked this person. Unblock them first."),
    ("error.blocked.name", "You blocked {name}. Unblock them first."),
    ("error.not_friends", "You’re not friends anymore. Add them again to send messages."),
    ("error.not_friends.name", "You’re not friends with {name} anymore. Add them again to send messages."),
    ("error.file_missing", "A file can’t be found or opened. Nothing was sent."),
    ("error.file_missing.file", "{file} can’t be found or opened. Nothing was sent."),
    ("error.not_a_file", "A file can’t be opened, so it wasn’t sent."),
    ("error.not_a_file.file", "{file} can’t be opened, so it wasn’t sent."),
    ("error.folder_not_supported", "Folders can’t be sent yet."),
    ("error.folder_not_supported.file", "Folders can’t be sent yet."),
    ("error.too_many_files", "Too many files at once. Nothing was sent."),
    ("error.too_many_files.max", "You can send up to {max} files at once. Nothing was sent."),
    ("error.source_changed", "A file changed since you attached it. Attach it again to send the current version."),
    ("error.source_changed.file", "{file} changed since you attached it. Attach it again to send the current version."),
    ("error.disk_full", "There isn’t enough space on this device. Free up some space, then try again."),
    ("error.disk_full.size", "There isn’t enough space on this device. Free up {size}, then try again."),
    (
        "error.disk_full.file",
        "There isn’t enough space on this device for {file}. Free up some space, then accept it again.",
    ),
    (
        "error.disk_full.file_size",
        "There isn’t enough space on this device for {file}. Free up {size}, then accept it again.",
    ),
    (
        "error.disk_full.sending",
        "There isn’t enough space on this device to send {file}. Free up some space, then try again.",
    ),
    ("error.picture_invalid", "That picture can’t be used. Choose a picture under 5 MB."),
    ("error.scope_invalid", "The assistant’s access to this chat has ended. Ask again."),
    ("error.stale", "This changed in the meantime. Have another look."),
    // Cancel pressed on a message that left meanwhile (cancel_message): it was not withdrawn, and this says why.
    ("error.stale.message_delivered", "{first} already has it, so it can’t be cancelled."),
    ("error.stale.message_sending", "It’s already on its way to {first}, so it can’t be cancelled."),
    // Written to a connection that dropped before their Mac answered: queued again, but it may have arrived.
    ("error.stale.message_sent", "{first} may already have it, so it can’t be cancelled."),
    ("error.internal", "Something went wrong in Friends. Try again."),
    ("error.internal.one_app", "Something went wrong. Try again."),
    (
        "error.internal.identity_not_removed",
        "Nothing was reset: Friends couldn’t remove your old ID from this computer. Make sure it’s unlocked, then \
         try again.",
    ),
    (
        "error.internal.identity_not_removed.phone",
        "Nothing was reset: Friends couldn’t remove your old ID from this device. Try again.",
    ),
    // Before this computer reaches friends online: true nearby and, once it does, online too.
    (
        "add_by_id.sent",
        "Request sent to {id}. They get it when you’re near each other or both online. We’ll tell you when they \
         accept.",
    ),
    // Once this computer reaches friends online: the request also travels through the Friends host, from and to
    // any computer of either person.
    ("add_by_id.sent.online", "Request sent to {id}. We’ll tell you when they accept."),
];
