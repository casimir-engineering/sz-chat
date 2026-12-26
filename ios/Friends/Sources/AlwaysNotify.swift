import SwiftUI

extension Friends {
    /// A chat can be excepted before its folder is muted.
    var exceptsAhead: Bool { mutesFolders && offered.contains("chat.notify.always") }

    /// The folder in “Even when … is muted”. Nil: the chat has no such switch.
    func exceptedFrom(_ chat: JSON) -> ChatFolder? {
        guard mutesFolders, chat["muted"] is Bool, let book = folderBook else { return nil }
        if let folder = mutingFolder(chat) { return folder }
        guard exceptsAhead else { return nil }
        let id = chat.text("conversation_id"), around = book.folders.filter { $0.ids.contains(id) }
        let folder = around.first(where:\.quiet) ?? around.first
        return book.folder(folder?.mutedIn) ?? folder
    }
}

/// The switch of a chat for notifying although its folder is muted, in its menu.
struct AlwaysNotifyButton: View {
    let chat: JSON
    @EnvironmentObject private var core: Friends

    var body: some View {
        if let folder = core.exceptedFrom(chat) {
            Toggle(isOn:Binding(get:{ chat.flag("always_notify") },set:{ MuteTimes.shared.always(chat.text("conversation_id"),$0) })) {
                Text("Always notify").shown()
                Text(verbatim:"Even when “\(folder.name)” is muted")
                Image(systemName:"bell.badge").shown()
            }
        }
    }
}

/// The same on the chat’s page.
struct AlwaysNotifyRow: View {
    let chat: JSON
    let id: String
    @EnvironmentObject private var core: Friends
    @State private var wanted: Bool?
    @State private var failed = false

    var body: some View {
        if let folder = core.exceptedFrom(chat.merging(["conversation_id":id]) { _,id in id }) {
            let now = chat.flag("always_notify")
            VStack(spacing:6) {
                Toggle(isOn:Binding(get:{ wanted ?? now },set:change)) {
                    VStack(alignment:.leading,spacing:2) {
                        Words("Always notify")
                        Text(verbatim:"Even when “\(folder.name)” is muted").font(.subheadline).foregroundStyle(.secondary)
                    }.frame(maxWidth:.infinity,alignment:.leading)
                }
                .disabled(wanted != nil).padding(.horizontal,16).padding(.vertical,10)
                .background(Color(uiColor:.secondarySystemGroupedBackground),in:RoundedRectangle(cornerRadius:22))
                if failed { Words("Couldn’t change this. Try again.").font(.footnote).foregroundStyle(.red) }
            }
            .padding(.top,6)
            .onChange(of:now) { _,_ in wanted = nil }
        }
    }

    private func change(_ value: Bool) {
        wanted = value
        failed = false
        MuteTimes.shared.always(id,value,failure:{ wanted = nil; failed = true }) { if chat.flag("always_notify") == value { wanted = nil } }
    }
}

/// The chats of a folder, those in the folders inside it too: which of them notify although it is muted.
struct AlwaysNotifyChats: View {
    let folder: ChatFolder
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    /// Tapped, and not in the list yet.
    @State private var wanted = [String:Bool]()
    @State private var failed = false
    @State private var query = ""

    private var chats: [JSON] {
        let ids = core.folderBook?.folder(folder.id)?.all ?? folder.all
        var seen = Set<String>()
        return (core.list.rows("rows") + core.groupRows).filter { row in
            let id = row.text("conversation_id")
            return ids.contains(id) && row["muted"] is Bool && core.shows(id) && seen.insert(id).inserted
        }.sorted { $0.text("title").localizedStandardCompare($1.text("title")) == .orderedAscending }
    }

    var body: some View {
        NavigationStack {
            List {
                let all = chats, shown = all.filter { PickMatch.matches(query,$0.text("title")) }
                Section {
                    if failed { Words("Couldn’t change this. Try again.").foregroundStyle(.red) }
                    ForEach(shown,id:\.chatID) { row($0) }
                    if all.isEmpty { Words("No chats").foregroundStyle(.secondary) }
                    else if shown.isEmpty { Words("No results").foregroundStyle(.secondary) }
                } header: { Text(verbatim:"Even when “\(folder.name)” is muted.").textCase(nil) }
            }
            // Here and not at each row: one can be scrolled away by then.
            .onChange(of:chats.filter { $0.flag("always_notify") }.map(\.chatID)) { _,on in wanted = wanted.filter { $0.value != on.contains($0.key) } }
            .searchable(text:$query,placement:.navigationBarDrawer(displayMode:.automatic),prompt:ScreenCover.own("Search"))
            .screen("Chats that always notify").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement:.confirmationAction) { Button(words:"Done") { dismiss() } } }
        }
        .onChange(of:core.folderAccount) { _,_ in dismiss() }
    }

    private func row(_ chat: JSON) -> some View {
        let id = chat.chatID, now = chat.flag("always_notify"), on = wanted[id] ?? now
        return Button {
            guard wanted[id] == nil else { return }
            wanted[id] = !on
            failed = false
            MuteTimes.shared.always(id,!on,failure:{ wanted[id] = nil; failed = true }) {
                // The new list usually came first.
                if chats.first(where:{ $0.chatID == id })?.flag("always_notify") == !on { wanted[id] = nil }
            }
        } label: {
            HStack(spacing:12) {
                Avatar(row:chat,size:40)
                Text(name:chat.text("title")).foregroundStyle(Color.primary).lineLimit(2)
                Spacer()
                Image(systemName:on ? "checkmark.square.fill" : "square").shown().font(.title2).foregroundStyle(on ? Color.accentColor : .secondary)
            }.contentShape(Rectangle())
        }
        .accessibilityElement(children:.combine).accessibilityAddTraits(on ? .isSelected : [])
    }
}

private extension JSON { var chatID: String { text("conversation_id") } }
