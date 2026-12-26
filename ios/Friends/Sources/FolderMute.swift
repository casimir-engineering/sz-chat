import SwiftUI

extension Friends {
    /// The muted folder that keeps this chat quiet, or would if the chat didn’t always notify.
    func mutingFolder(_ chat: JSON) -> ChatFolder? {
        mutesFolders ? folderBook?.folder(chat.text("folder_muted").nonempty) : nil
    }

    /// Only the folder mutes it.
    func onlyMuted(with chat: JSON) -> ChatFolder? {
        chat.flag("muted") && !chat.flag("muted_itself") ? mutingFolder(chat) : nil
    }

    /// For a chat that always notifies: the muted folder that would keep it quiet.
    func alwaysNotifies(despite chat: JSON) -> ChatFolder? {
        !chat.flag("muted") && chat.flag("always_notify") ? mutingFolder(chat) : nil
    }

    /// Without `until`, for good.
    func muteFolder(_ id: String, _ muted: Bool, until: Date? = nil, failure: (() -> Void)? = nil, done: @escaping () -> Void = {}) {
        setMuted("set_folder_muted",["folder_id":id],muted,until:until,showResultMessage:false,failure:{ [weak self] _ in
            if let failure { failure() }
            else { self?.notice = muted ? "Couldn’t mute this folder. Try again." : "Couldn’t unmute this folder. Try again." }
        }) { [weak self] _ in self?.refreshFolders(then:done) }
    }

    /// Unmutes chats of the list, and says it once if a muted folder doesn’t count for them any more.
    func unmute(_ chats: [JSON]) {
        var left = chats.count
        var heard = [ChatFolder](), count = 0
        let next = {
            left -= 1
            if left == 0, let words = FolderMute.words(heard,chats:count) { ListNotes.shared.change = FolderChange(words:words) }
        }
        for chat in chats {
            let folder = mutingFolder(chat)
            MuteTimes.shared.unmute(chat.text("conversation_id"),failure:{ [weak self] in
                self?.notice = "Couldn’t unmute this chat. Try again."
                next()
            }) {
                if let folder { heard.append(folder); count += 1 }
                next()
            }
        }
    }
}

enum FolderMute {
    static func with(_ folder: ChatFolder) -> String { "Muted with “\(folder.name)”" }

    static func words(_ folders: [ChatFolder], chats: Int) -> String? {
        guard let first = folders.first else { return nil }
        let which = folders.allSatisfy { $0.id == first.id } ? "“\(first.name)” is muted." : "their folders are muted."
        return (chats == 1 ? "This chat now notifies you" : "These chats now notify you") + ", even while " + which
    }

    /// What muting this folder does, before it is chosen.
    static func note(_ folder: ChatFolder, _ core: Friends) -> String {
        guard let book = core.folderBook else { return "" }
        let later = "Chats you add later are muted too."
        let all = book.within(folder.id)
        let says = all.count > 1 ? "This includes the folders inside it. " + later : later
        // Those that another folder keeps loud, or the person.
        let loud = Set(book.folders.filter { !$0.quiet && !all.contains($0.id) }.flatMap(\.ids))
        var seen = Set<String>()
        let still = (core.list.rows("rows") + core.groupRows).filter { row in
            let id = row.text("conversation_id")
            return folder.all.contains(id) && seen.insert(id).inserted && core.shows(id) && !row.flag("muted")
                && (row.flag("always_notify") || loud.contains(id))
        }.count
        guard still > 0 else { return says }
        return says + (still == 1
            ? " 1 of its chats will still notify you, because it is also in a folder that isn’t muted or is set to always notify."
            : " \(still) of its chats will still notify you, because they are also in a folder that isn’t muted or are set to always notify.")
    }
}

/// Asks for how long a folder is muted.
struct MuteFolderQuestion: ViewModifier {
    let folder: ChatFolder?
    @Binding var asking: Bool
    let choose: (ChatFolder, Date?) -> Void
    @EnvironmentObject private var core: Friends
    @State private var listing: ChatFolder?

    func body(content: Content) -> some View {
        content.alert("Mute “\(folder?.name ?? "")”",isPresented:$asking,presenting:folder) { folder in
            if core.exceptsAhead { Button { listing = folder } label: { Words("Chats that always notify") } }
            MuteTimes.choices { choose(folder,$0) }
            Button("Cancel",role:.cancel) {}
        } message: { folder in if asking { Text(verbatim:FolderMute.note(folder,core)) } }
        // Back to the question, unless the folder went away meanwhile.
        .coveredSheet(item:$listing,onDismiss:{ asking = core.folderBook?.folder(folder?.id) != nil }) { AlwaysNotifyChats(folder:$0) }
    }
}

/// The entry in the menu of a folder.
struct FolderMuteButton: View {
    let folder: ChatFolder
    /// Asks for how long.
    let ask: () -> Void
    /// Shows the folder that mutes this one.
    let open: (String) -> Void
    var done: () -> Void = {}
    @EnvironmentObject private var core: Friends

    var body: some View {
        if core.mutesFolders {
            if let around = folder.mutedIn {
                if let outer = core.folderBook?.folder(around) {
                    Button { open(outer.id) } label: { Label(FolderMute.with(outer),systemImage:"bell.slash") }
                }
            } else if folder.muted {
                Button { core.muteFolder(folder.id,false,done:done) } label: { Label("Unmute",systemImage:"bell").shown() }
            } else {
                Button(action:ask) { Label("Mute",systemImage:"bell.slash").shown() }
            }
        }
    }
}

/// The switch on the page of a folder.
struct MuteFolder: View {
    let folder: ChatFolder
    let open: (String) -> Void
    @EnvironmentObject private var core: Friends
    @State private var wanted: Bool?
    @State private var failed = false
    @State private var asking = false

    var body: some View {
        let muted = wanted ?? folder.muted
        if core.mutesFolders {
            Section {
                if let around = folder.mutedIn {
                    if let outer = core.folderBook?.folder(around) {
                        Button { open(outer.id) } label: {
                            HStack {
                                Text(verbatim:FolderMute.with(outer)).foregroundStyle(Color.primary)
                                Spacer()
                                Image(systemName:"chevron.right").shown().font(.caption.bold()).foregroundStyle(.tertiary)
                            }
                        }
                    }
                } else {
                    Toggle(isOn:Binding(get:{ muted },set:{ if $0 { asking = true } else { change(false) } })) {
                        VStack(alignment:.leading,spacing:2) {
                            Words("Mute notifications")
                            if muted, folder.muted, let end = folder.mutedUntil {
                                Text(verbatim:MuteTimes.words(end)).shown().font(.subheadline).foregroundStyle(.secondary)
                            }
                        }
                    }.disabled(wanted != nil)
                }
            } footer: {
                if failed { Words("Couldn’t change this. Try again.").foregroundStyle(.red) }
            }
            .modifier(MuteFolderQuestion(folder:folder,asking:$asking) { change(true,until:$1) })
        }
    }

    private func change(_ value: Bool, until: Date? = nil) {
        wanted = value
        failed = false
        core.muteFolder(folder.id,value,until:until,failure:{ wanted = nil; failed = true }) { wanted = nil }
    }
}
