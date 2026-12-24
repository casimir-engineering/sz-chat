//! The English catalog: one profile on several computers (`SZFriendsCatalogDevices.m`). The reader is the person, on
//! one of their own computers: they think of computers, not of what makes them belong to a profile, so nothing here
//! names that.

pub(super) const DEVICES: &[(&str, &str)] = &[
    // Profile › Your computers. {name} is the computer's name, {system} "macOS 26.1" or "Linux", {last} when it
    // last connected to this one: devices.last.* below or the list's time words ("14:32", "Yesterday", "3 Oct").
    ("devices.title", "Your computers"),
    // Once one of them is a phone, and what a phone's system says there: what it is, not a version number.
    ("devices.title.phones", "Your computers and phones"),
    ("devices.system.android", "Android phone"),
    ("devices.system.ios", "iPhone or iPad"),
    // How to add one, from this computer's side: the steps name what the person does there and here. {id} is this
    // profile's ID.
    ("devices.add.title", "Add a computer or phone"),
    ("devices.add.step.open", "On the other computer or phone, open Friends and choose Use my existing profile."),
    // Read in an app whose people know Friends only as that app ([`Audience::one_app`]).
    (
        "devices.add.step.open.one_app",
        "On the other computer or phone, open {apps} and choose Use my existing profile.",
    ),
    (
        "devices.add.step.approve.one_app",
        "Choose Approve when the request appears here, then type the code this computer shows on the other one.",
    ),
    (
        "devices.add.step.approve.phone.one_app",
        "Choose Approve when the request appears here, then type the code this device shows on the other one.",
    ),
    ("devices.add.step.id", "Type this ID there: {id}"),
    (
        "devices.add.step.approve",
        "Choose Approve when the request appears in Friends here, then type the code this computer shows on the other \
         one.",
    ),
    // A phone or tablet (`files.share`) is a device, not a computer, in its own words. Only the portable core serves
    // one.
    ("devices.title.phone", "Your devices"),
    (
        "devices.add.step.approve.phone",
        "Choose Approve when the request appears in Friends here, then type the code this device shows on the other \
         one.",
    ),
    ("devices.last.this_computer.phone", "This device"),
    ("devices.last.never.phone", "Not connected to this device yet"),
    ("devices.accessibility.this_computer.phone", "{name}, {system}, this device"),
    ("devices.accessibility.never.phone", "{name}, {system}, not connected to this device yet"),
    ("devices.rename.placeholder.phone", "Device name"),
    ("devices.detail", "{system} · {last}"),
    ("devices.last.this_computer", "This computer"),
    ("devices.last.now", "Now"),
    ("devices.last.minutes.one", "1 min ago"),
    ("devices.last.minutes.other", "{count} min ago"),
    ("devices.last.never", "Not connected to this computer yet"),
    ("devices.accessibility.this_computer", "{name}, {system}, this computer"),
    ("devices.accessibility.now", "{name}, {system}, connected now"),
    // {last} spoken: "yesterday", "14:32", "3 October", "5 minutes ago".
    ("devices.accessibility.seen", "{name}, {system}, last connected {last}"),
    ("devices.accessibility.never", "{name}, {system}, not connected to this computer yet"),
    ("devices.last.minutes.spoken.one", "1 minute ago"),
    ("devices.last.minutes.spoken.other", "{count} minutes ago"),
    // Only on this computer's own row: the name the person's other computers show for it.
    ("devices.rename.label", "Rename"),
    ("devices.rename.placeholder", "Computer name"),
    ("devices.rename.button", "Save"),
    // Remove asks first. The person wonders what happens to that computer (it stops), to their friends (they stop
    // taking anything from it, once one of the person's computers has told them) and to what is already on it
    // (it stays: removing is not erasing, which matters for a lost laptop).
    ("devices.remove", "Remove…"),
    ("devices.remove.confirm.title", "Remove {device}?"),
    (
        "devices.remove.confirm.body",
        "{device} stops getting your messages and files. Your friends stop accepting messages from it as soon as one \
         of your computers connects to them. Chats already on it stay there. To use Friends on it again, start over \
         there, then add it to your profile again.",
    ),
    (
        "devices.remove.confirm.body.one_app",
        "{device} stops getting your messages and files. Your friends stop accepting messages from it as soon as one \
         of your computers connects to them. Chats already on it stay there. To use {apps} on it again, start over \
         there, then add it to your profile again.",
    ),
    ("devices.remove.confirm.button", "Remove"),
    // Before the question's own words: what would be lost with it.
    (
        "devices.remove.files.one",
        "1 file ({size}) is only on {device}. Once it is removed, you can’t get that file here anymore. Copy it \
         first if you want to keep it.",
    ),
    (
        "devices.remove.files.other",
        "{count} files ({size}) are only on {device}. Once it is removed, you can’t get them here anymore. Copy them \
         first if you want to keep them.",
    ),
    ("devices.remove.files.copying.one", "1 file ({size}) is still being copied from {device}. Wait until it is here."),
    (
        "devices.remove.files.copying.other",
        "{count} files ({size}) are still being copied from {device}. Wait until they are here.",
    ),
    ("devices.remove.files.copy", "Copy files first"),
    (
        "devices.remove.undelivered.one",
        "1 file you sent from {device} hasn’t been downloaded by your friend yet. Once it is removed they can’t get \
         that file, so send it again from here.",
    ),
    (
        "devices.remove.undelivered.other",
        "{count} files you sent from {device} haven’t been downloaded by your friends yet. Once it is removed they \
         can’t get them, so send them again from here.",
    ),
    ("devices.remove.arriving", "Messages from {device} are still arriving here. Wait a moment before you remove it."),
    ("devices.remove.since", "Last connected: {last}. Anything added on {device} since then isn’t here."),
    ("devices.remove.never", "{device} hasn’t connected here yet, so nothing that is only on it is here."),
    // Under the list of the person's devices: files that are only on the others.
    ("devices.files.elsewhere.one", "1 file ({size}) is only on your other devices"),
    ("devices.files.elsewhere.other", "{count} files ({size}) are only on your other devices"),
    ("devices.files.copying.one", "Copying 1 file ({size}) here"),
    ("devices.files.copying.other", "Copying {count} files ({size}) here"),
    ("devices.files.waiting.one", "1 file ({size}) is copied when the device it is on is online with {apps} open"),
    (
        "devices.files.waiting.other",
        "{count} files ({size}) are copied when the devices they are on are online with {apps} open",
    ),
    ("devices.files.copy", "Copy all here"),
    ("devices.files.stop", "Stop"),
    ("devices.files.only_here.one", "1 file ({size}) is only on this device. To keep it, choose Copy all here on another device before you erase this one."),
    (
        "devices.files.only_here.other",
        "{count} files ({size}) are only on this device. To keep them, choose Copy all here on another device before you erase this \
         one.",
    ),
    // The list on a computer another of the person's computers removed. It answers what happened and what they
    // can still do; the chats stay readable, so the rows stay.
    ("device_removed.title", "This computer was removed from your profile"),
    (
        "device_removed.body",
        "Another of your computers removed it, so it no longer sends or receives messages. Your chats here stay \
         readable. To use Friends here again, start over, then choose Use my existing profile.",
    ),
    (
        "device_removed.body.one_app",
        "Another of your computers removed it, so it no longer sends or receives messages. Your chats here stay \
         readable. To use {apps} here again, start over, then choose Use my existing profile.",
    ),
    ("device_removed.action", "Start Over…"),
    ("device_removed.confirm.title", "Start over on this computer?"),
    (
        "device_removed.confirm.body",
        "This deletes the chats on this computer. Your other computers keep theirs. Files you received stay where they were saved.",
    ),
    ("device_removed.confirm.button", "Start Over"),
    ("device_removed.drop_refusal", "This computer can’t send anymore"),
    // A fresh list's name prompt, for someone who already uses Friends on another computer.
    // You: a conversation with yourself, on all your computers.
    ("you.title", "You"),
    ("you.subtitle.empty", "Send yourself messages and files"),
    // You's words about the person's other computers: with one other, named ({device}), ".one"; once one of them is a
    // phone or tablet, ".phones"; on a phone, which calls them all devices, ".phone" (only the portable core serves
    // those).
    ("you.header.subtitle", "On all your computers"),
    ("you.header.subtitle.one", "Here and on {device}"),
    ("you.header.subtitle.phones", "On all your computers and phones"),
    ("you.header.subtitle.phone", "On all your devices"),
    ("you.header.accessibility", "You, on all your computers"),
    ("you.header.accessibility.one", "You, here and on {device}"),
    ("you.header.accessibility.phones", "You, on all your computers and phones"),
    ("you.header.accessibility.phone", "You, on all your devices"),
    ("you.row.accessibility", "You, {preview}, {time}"),
    ("you.row.accessibility.empty", "You, send yourself messages and files"),
    ("you.drop_label", "Send to all your computers"),
    ("you.drop_label.one", "Send to {device}"),
    ("you.drop_label.phones", "Send to all your computers and phones"),
    ("you.drop_label.phone", "Send to all your devices"),
    ("you.composer.placeholder", "Message yourself"),
    // Under the composer only while something here has not reached every computer yet.
    ("you.composer.note.waiting", "What you send here reaches your other computers when {apps} is open on them."),
    ("you.composer.note.waiting.one", "What you send here reaches {device} when {apps} is open on it."),
    (
        "you.composer.note.waiting.phones",
        "What you send here reaches your other computers and phones when {apps} is open on them.",
    ),
    ("you.composer.note.waiting.phone", "What you send here reaches your other devices when {apps} is open on them."),
    ("you.status.queued", "Waiting for your other computers"),
    ("you.status.queued.one", "Waiting for {device}"),
    ("you.status.queued.phones", "Waiting for your other computers and phones"),
    ("you.status.queued.phone", "Waiting for your other devices"),
    ("you.status.delivered", "On all your computers"),
    ("you.status.delivered.one", "Here and on {device}"),
    ("you.status.delivered.phones", "On all your computers and phones"),
    ("you.status.delivered.phone", "On all your devices"),
    ("you.transfer.status.queued", "Shows on your other computers when they connect"),
    ("you.transfer.status.sending", "Copying to your other computers · {percent}%"),
    ("you.transfer.status.listed", "Ready to download on your other computers"),
    ("you.transfer.status.delivered", "On all your computers"),
    ("you.transfer.status.queued.one", "Shows on {device} when it connects"),
    ("you.transfer.status.queued.phones", "Shows on your other computers and phones when they connect"),
    ("you.transfer.status.queued.phone", "Shows on your other devices when they connect"),
    ("you.transfer.status.sending.one", "Copying to {device} · {percent}%"),
    ("you.transfer.status.sending.phones", "Copying to your other computers and phones · {percent}%"),
    ("you.transfer.status.sending.phone", "Copying to your other devices · {percent}%"),
    ("you.transfer.status.listed.one", "Ready to download on {device}"),
    ("you.transfer.status.listed.phones", "Ready to download on your other computers and phones"),
    ("you.transfer.status.listed.phone", "Ready to download on your other devices"),
    ("you.transfer.status.delivered.one", "Here and on {device}"),
    ("you.transfer.status.delivered.phones", "On all your computers and phones"),
    ("you.transfer.status.delivered.phone", "On all your devices"),
    // A file the person sent to You that is still here but changed since (edited where it was sent from, or the copy
    // here edited): it opens here; the version sent is not here anymore.
    ("you.transfer.status.changed", "Changed since you sent it"),
    // A You file whose copy as sent none of the person's devices holds anymore (moved off the disk, deleted, or changed
    // on another device, and never downloaded elsewhere): nothing can bring it back. Said of the copy sent, not the
    // file: another device may still have the file, changed.
    ("you.transfer.status.gone", "None of your computers has the copy you sent"),
    ("you.transfer.status.gone.one", "Not here · {device} doesn’t have the copy you sent"),
    ("you.transfer.status.gone.phones", "None of your computers or phones has the copy you sent"),
    ("you.transfer.status.gone.phone", "None of your devices has the copy you sent"),
    // The You row's route tooltip: each of the person's other computers connected now, one per line, with how it is
    // connected ({route} is a route label, "Nearby, on your network"); read aloud joined by "; ".
    ("you.route.device", "{device} · {route}"),
    ("you.route.spoken", "{device}, {route}"),
    // The You row's route tooltip while none of the person's other computers is connected: they have none yet, or
    // none is connected now.
    ("you.route.alone", "No other computers yet"),
    ("you.route.alone.phone", "No other devices yet"),
    ("you.route.none_connected", "Your other computers aren’t connected right now"),
    ("you.route.none_connected.one", "{device} isn’t connected right now"),
    ("you.route.none_connected.phones", "Your other computers and phones aren’t connected right now"),
    ("you.route.none_connected.phone", "Your other devices aren’t connected right now"),
    // A file another of the person's computers holds and this one does not have yet: listed here, and copied only
    // when the person presses Download here. {device} is that computer's name.
    ("transfer.status.on_device", "On {device}"),
    ("transfer.status.on_device.away", "On {device}, last connected {last}"),
    ("transfer.action.fetch", "Download here"),
    ("transfer.status.fetching", "Copying from {device} · {percent}%"),
    ("transfer.status.fetch_waiting", "Copies when {device} is nearby with {apps} open"),
    ("transfer.status.fetch_waiting.online", "Copies when {device} is online or nearby with {apps} open"),
    ("transfer.progress.copying", "Copying, {percent} percent"),
    // These files read aloud: who sent it, the file's facts, then where it is ({status}, said mid-sentence).
    ("devices.spoken.transfer.in", "{sender} sent {file}, {kind}, {size}, {status}"),
    ("devices.spoken.transfer.out", "You sent {file}, {kind}, {size}, {status}"),
    (
        "devices.spoken.transfer.fetching",
        "{sender} sent {file}, {kind}, {size}, copying from {device}, {percent} percent",
    ),
    (
        "you.transfer.spoken.sending",
        "You are copying {file}, {kind}, {size}, to your other computers, {percent} percent",
    ),
    ("you.transfer.spoken.sending.one", "You are copying {file}, {kind}, {size}, to {device}, {percent} percent"),
    (
        "you.transfer.spoken.sending.phones",
        "You are copying {file}, {kind}, {size}, to your other computers and phones, {percent} percent",
    ),
    (
        "you.transfer.spoken.sending.phone",
        "You are copying {file}, {kind}, {size}, to your other devices, {percent} percent",
    ),
    ("you.transfer.spoken.queued", "You sent {file}, {kind}, {size}. {status}."),
    // A file the person moved or deleted here (PROTOCOL.md § Getting a file again), and Get again from the friend
    // who sent it when none of their computers has it. {name} is that friend's display name.
    ("transfer.status.missing", "Moved or deleted"),
    ("transfer.action.again", "Get again"),
    ("transfer.status.again_gone", "{name} doesn’t have this file anymore."),
    ("devices.spoken.transfer.gone", "{sender} sent {file}, {kind}, {size}. {status}."),
    // Delete history on a profile with several computers: where it is deleted, and when the others follow.
    ("details.history.note.devices", "Clears this chat on all your computers."),
    ("details.history.note.friend.devices", "Clears this chat on all your computers. {first} stays your friend."),
    ("details.history.note.devices.phone", "Clears this chat on all your devices."),
    ("details.history.note.friend.devices.phone", "Clears this chat on all your devices. {first} stays your friend."),
    (
        "details.history.confirm.goes.devices.phone",
        "Your messages and file history with {first} are deleted from this device, and from your other devices as \
         soon as they connect. Anything still waiting to go to {first} won’t be sent.",
    ),
    (
        "details.history.confirm.goes.devices",
        "Your messages and file history with {first} are deleted from this computer, and from your other computers as \
         soon as they connect. Anything still waiting to go to {first} won’t be sent.",
    ),
    (
        "settings.history.note.devices",
        "Stored on all your computers. Deleting it keeps your friends and the files you received.",
    ),
    (
        "settings.history.confirm.body.devices",
        "Your messages and file history, with every friend and in You, are deleted from this computer, and from your \
         other computers as soon as they connect. Anything still waiting to go won’t be sent. You keep your friends, \
         and they keep their own copies of your chats. Files you received stay where they were saved.",
    ),
    (
        "settings.history.confirm.body.assistant.devices",
        "Your messages and file history, with every friend and in You, are deleted from this computer, and from your \
         other computers as soon as they connect. Anything still waiting to go won’t be sent. You keep your friends, \
         and they keep their own copies of your chats. Files you received stay where they were saved. AI chat answers \
         that quoted your chats stay in Chats until you delete them there.",
    ),
    // Replies.
    ("error.not_found.device", "That computer was already removed."),
    ("error.not_found.fetch", "This file isn’t on your other computers anymore."),
    ("error.not_found.again", "This file isn’t in this chat anymore."),
    ("error.not_allowed.device_removed", "This computer was removed from your profile, so it can’t send anything."),
    ("error.name_invalid.device", "That name is too long or has a line break. Try a shorter one."),
    ("error.name_invalid.device.empty", "Type a name for this computer."),
];
