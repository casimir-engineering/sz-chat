import PhotosUI
import SwiftUI

extension Friends {
    func refreshFolders() {
        let account = folderAccount
        guard ready, supportsFolders, !account.isEmpty else { return }
        call("chat_folders", [:], showResultMessage:false, failure:{ _ in
            if self.folderAccount == account { self.foldersFailed = true }
        }) { response in
            guard self.folderAccount == account else { return }
            guard let book = FolderBook(response) else { self.foldersFailed = true; return }
            guard book.revision >= self.folderBook?.revision ?? 0 else { return }
            self.folderBook = book
        }
    }

    func updateFolders(_ book: FolderBook, actions: [JSON] = [], proposal: AssistantPlan? = nil, undo: Bool = false,
                       done: @escaping (String?) -> Void) {
        let account = folderAccount
        guard !editingFolders, !account.isEmpty, self.folderBook == book, ready, supportsFolders else {
            done("Folders changed. Review your selection.")
            return
        }
        var fields: JSON = ["revision":book.revision]
        if !undo {
            fields["agent"] = proposal != nil
            fields["actions"] = proposal?.actions ?? actions
            if let proposal {
                guard assistant.active == proposal.request.agent, proposal.request.book == book else {
                    done("The agent changed. Review again.")
                    return
                }
                fields.merge(proposal.request.agent.reference) { _,new in new }
                fields["ticket"] = proposal.ticket
            }
        }
        editingFolders = true
        call(undo ? "chat_folders_undo" : "chat_folders_apply", fields, showResultMessage:false,
             failure:{ error in
            guard self.folderAccount == account else { return }
            self.editingFolders = false
            let stale = error.text("code") == "conflict"
            if stale { self.refreshFolders() }
            done(stale ? "Folders changed. Reopen to review." : "Couldn’t save. Check folder names and chats.")
        }) { result in
            guard self.folderAccount == account else { return }
            self.editingFolders = false
            guard let next = FolderBook(result) else {
                self.refreshFolders()
                done("Refresh folders to check your changes.")
                return
            }
            self.folderBook = next
            done(nil)
        }
    }

    func undoAllAssistant(done: @escaping (String?) -> Void) {
        guard let book = folderBook, !editingFolders, vault != nil else { done("Chat storage is unavailable."); return }
        let finish: (String?) -> Void = { error in
            if let error { done(error); return }
            let ringing = self.local.assistantUndo?.preferences["backgroundCallRinging"] != nil
            self.edit { $0.undoAssistant() }
            if ringing { PushWake.shared.sync() }
            self.flush()
            self.assistant.resetPlan()
            done(nil)
        }
        if book.canUndo { updateFolders(book, undo:true, done:finish) }
        else { finish(nil) }
    }
}

/// The chats of SZ Chat, and those of each linked app.
struct AppTabs: View {
    let apps: [LinkedApp]
    @Binding var appID: String?
    @Namespace private var underline
    @Environment(\.accessibilityReduceMotion) private var reduced
    var body: some View {
        ScrollView(.horizontal) {
            HStack(spacing:21) {
                tab(nil)
                ForEach(apps) { tab($0) }
            }.padding(.horizontal)
        }.scrollIndicators(.hidden).frame(maxWidth:.infinity,alignment:.leading).background(.bar)
    }
    private func tab(_ app: LinkedApp?) -> some View {
        let active = appID == app?.id
        return Button {
            withAnimation(reduced ? nil : .snappy(duration:0.22)) { appID = app?.id }
        } label: {
            HStack(spacing:6) {
                if let app {
                    AppIcon(name:app.name,size:20,icon:app.icon)
                    Text(verbatim:app.name)
                    UnreadBadge(count:app.unread)
                } else { Words("Chats") }
            }
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(active ? Color.accentColor : .secondary)
                .frame(minHeight:44)
                .overlay(alignment:.bottom) {
                    if active {
                        Capsule().fill(.tint).frame(height:3).matchedGeometryEffect(id:"active", in:underline)
                    }
                }
        }.accessibilityLabel(app.map { $0.unread > 0 ? "\($0.name), \($0.unread) unread" : $0.name } ?? "Chats")
            .accessibilityAddTraits(active ? .isSelected : [])
    }
}

/// A folder in the main list stands for its chats, which show nowhere else in it.
struct FolderRow: View {
    let folder: ChatFolder
    /// Those that aren’t archived.
    let chats: [JSON]

    static func time(_ row: JSON) -> Int { (row["timestamp_ms"] as? NSNumber)?.intValue ?? 0 }
    static func newest(_ chats: [JSON]) -> JSON? {
        chats.max { time($0) < time($1) }.flatMap { time($0) > 0 ? $0 : nil }
    }
    /// The chat’s name and its newest message, which may name the same person already.
    private static func preview(_ row: JSON) -> Text {
        let title = row.text("title"), text = row.text("subtitle")
        if text.hasPrefix(title + " ") { return Text(verbatim:text).foregroundStyle(.secondary) }
        var said = text
        if let end = text.range(of:": "), end.lowerBound > text.startIndex {
            let name = text[..<end.lowerBound]
            if title == name || title.hasPrefix(name + " ") { said = String(text[end.upperBound...]) }
        }
        return Text(verbatim:title).foregroundStyle(.primary) + Text(verbatim:": " + said).foregroundStyle(.secondary)
    }
    private static func unread(_ chats: [JSON]) -> Int {
        chats.reduce(0) { $0 + (($1["unread_count"] as? Int).flatMap { $0 > 0 ? $0 : nil } ?? ($1.flag("unread") ? 1 : 0)) }
    }

    var body: some View {
        let newest = Self.newest(chats)
        let unread = Self.unread(chats.filter { !$0.flag("muted") })
        NavigationLink(value:ChatDestination(folder:folder.id)) {
            HStack(spacing:12) {
                FolderIcon(folder:folder,size:52)
                VStack(alignment:.leading,spacing:4) {
                    HStack {
                        Text(verbatim:folder.name).font(.headline).lineLimit(1)
                        Spacer()
                        Text(verbatim:newest?.text("time_label") ?? "").shown().font(.caption).foregroundStyle(.secondary)
                    }
                    HStack {
                        if let newest {
                            Self.preview(newest)
                                .font(.subheadline).lineLimit(2)
                        }
                        Spacer()
                        if chats.contains(where:{ $0.flag("mentioned") }) {
                            Image(systemName:"at").shown().font(.subheadline.bold()).foregroundStyle(.tint).accessibilityLabel("You were mentioned")
                        }
                        UnreadBadge(count:unread > 0 ? unread : Self.unread(chats),quiet:unread == 0)
                    }
                }
            }
        }.listRowBackground(Color.clear)
    }
}

struct FolderEdit: Identifiable {
    let id = UUID()
    let book: FolderBook
    var folder: ChatFolder?
    var selected: Set<String> = []
}

struct FolderManager: View {
    @EnvironmentObject private var core: Friends
    @State private var editor: FolderEdit?
    @State private var deleting: ChatFolder?
    @State private var problem: String?
    @State private var query = ""
    var body: some View {
        List {
            if let book = core.folderBook {
                let shown = book.folders.filter { PickMatch.matches(query,$0.name) }
                Section {
                    Button { editor = FolderEdit(book:book) } label: { Label("New folder", systemImage:"folder.badge.plus").shown() }
                    PickSearch(query:$query,count:book.folders.count)
                    if shown.isEmpty && !query.isEmpty { NothingFound() }
                    ForEach(shown) { folder in
                        Button { editor = FolderEdit(book:book, folder:folder, selected:folder.ids) } label: {
                            HStack {
                                FolderIcon(folder:folder,size:32)
                                Text(verbatim:folder.name).foregroundStyle(.primary)
                                Spacer()
                                Text(folder.ids.filter(core.shows).count.formatted()).foregroundStyle(.secondary)
                                Image(systemName:"chevron.right").shown().font(.caption.bold()).foregroundStyle(.tertiary)
                            }
                        }
                        .swipeActions {
                            Button(role:.destructive) { deleting = folder } label: { Label("Delete",systemImage:"trash").shown() }
                        }
                    }
                    .onMove { indices, to in
                        guard let from = indices.first, indices.count == 1 else { return }
                        let index = to > from ? to - 1 : to
                        guard index != from else { return }
                        core.updateFolders(book, actions:[["op":"move","folder_id":book.folders[from].id,"index":index]]) { problem = $0 }
                    }
                    // Places in a searched list are not places in the whole one.
                    .moveDisabled(!query.isEmpty)
                } footer: {
                    if core.sharesFolders { Words("Your folders are the same on all your devices. Deleting a folder keeps its chats.") }
                    else { Words("Folders organize chats on this device. Deleting a folder keeps its chats.") }
                }
                if let problem { Text(problem).foregroundStyle(.red) }
            } else {
                Button(words:"Reload folders") { core.refreshFolders() }
            }
            if core.supportsPlugins { PluginSettings() }
        }
        .disabled(core.editingFolders)
        .screen("Chat folders").navigationBarTitleDisplayMode(.inline)
        .scanButton()
        .toolbar { if (core.folderBook?.folders.count ?? 0) > 1 { EditButton() } }
        .coveredSheet(item:$editor) { FolderEditor(edit:$0) }
        .alert("Delete “\(deleting?.name ?? "")”?", isPresented:Binding(
            get:{ deleting != nil }, set:{ if !$0 { deleting = nil } }), presenting:deleting) { folder in
            Button("Delete folder", role:.destructive) {
                guard let book = core.folderBook, book.folder(folder.id) == folder else { return }
                core.updateFolders(book, actions:[["op":"delete","folder_id":folder.id]]) { problem = $0 }
            }
            Button("Cancel",role:.cancel) {}
        } message: { folder in
            // An app’s chats were never in the main list.
            Text(folder.ids.allSatisfy(LinkedChat.isRef) ? "Its chats stay."
                : "Its chats stay. They show in the main list again, unless they’re in another folder.")
        }
    }
}

struct SelectableRow<Content: View>: View {
    let id: String
    @Binding var selected: Set<String>
    @ViewBuilder let content: Content

    var body: some View {
        let active = selected.contains(id)
        Button {
            if !selected.insert(id).inserted { selected.remove(id) }
        } label: {
            HStack {
                Image(systemName:active ? "checkmark.circle.fill" : "circle").shown()
                    .font(.title2).foregroundStyle(active ? Color.accentColor : .secondary)
                content.foregroundStyle(.primary)
            }.contentShape(Rectangle())
        }.accessibilityAddTraits(active ? .isSelected : [])
    }
}

struct MoreChats: View {
    @EnvironmentObject private var core: Friends
    var body: some View {
        Button(words:"Show more chats") { core.loadMoreChats() }.listRowBackground(Color.clear)
    }
}

struct ChatSelectionRows: View {
    let choices: [ChatChoice]
    @Binding var selected: Set<String>
    var note: StaticString?
    @EnvironmentObject private var core: Friends
    @State private var query = ""
    var body: some View {
        let matches = choices.filter { $0.matches(query) }
        Section {
            PickSearch(query:$query,count:choices.count,prompt:"Search chats")
            if !matches.isEmpty {
                let ids = Set(matches.map(\.id))
                let all = ids.isSubset(of:selected)
                Button(all ? "Deselect shown" : "Select all shown") {
                    if all { selected.subtract(ids) } else { selected.formUnion(ids) }
                }
            }
            ForEach(matches) { chat in
                Button {
                    if !selected.insert(chat.id).inserted { selected.remove(chat.id) }
                } label: {
                    HStack(spacing:12) {
                        let active = selected.contains(chat.id)
                        Image(systemName:active ? "checkmark.circle.fill" : "circle").shown()
                            .font(.title2).foregroundStyle(active ? Color.accentColor : .secondary)
                        Avatar(row:chat.row)
                        Text(verbatim:chat.title).foregroundStyle(.primary).lineLimit(2)
                        Spacer()
                    }.contentShape(Rectangle())
                }.accessibilityAddTraits(selected.contains(chat.id) ? .isSelected : [])
            }
            if matches.isEmpty && !query.isEmpty { NothingFound() }
        } header: { Text("Chats · \(selected.filter(core.shows).count) selected") }
        footer: { if let note { Words(note) } }
    }
}

struct FolderPick: Identifiable {
    let id = UUID()
    let book: FolderBook
    let chats: Set<String>
}

/// Calls back without a folder for a new one.
struct FolderChooser: View {
    let folders: [ChatFolder]
    let choose: (ChatFolder?) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""
    var body: some View {
        NavigationStack {
            List {
                let shown = folders.filter { PickMatch.matches(query,$0.name) }
                PickSearch(query:$query,count:folders.count,prompt:"Search folders")
                Button { choose(nil); dismiss() } label: { Label("New folder",systemImage:"folder.badge.plus").shown() }
                if shown.isEmpty { NothingFound() }
                ForEach(shown) { folder in
                    Button { choose(folder); dismiss() } label: {
                        Label { Text(verbatim:folder.name).foregroundStyle(.primary) } icon: { FolderIcon(folder:folder,size:28) }
                    }
                }
            }
            .screen("Add to folder").navigationBarTitleDisplayMode(.inline)
            .toolbar { Button(words:"Cancel") { dismiss() } }
        }
    }
}

struct FolderEditor: View {
    let edit: FolderEdit
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @State private var name: String
    @State private var selected: Set<String>
    @State private var problem: String?
    @State private var picked: PhotosPickerItem?
    @State private var photo: ProfilePhoto?
    @State private var bare = false
    @State private var saving = false

    init(edit: FolderEdit) {
        self.edit = edit
        _name = State(initialValue:edit.folder?.name ?? "")
        _selected = State(initialValue:edit.selected)
    }
    private var duplicate: Bool {
        guard let cleaned = ChatFolder.title(name) else { return false }
        return edit.book.folders.contains { $0.id != edit.folder?.id && $0.name.lowercased() == cleaned.lowercased() }
    }
    private var edits: [JSON] { FolderBook.edits(edit.folder,name:name,ids:selected) }
    private var repainted: Bool { photo != nil || bare }

    private func save() {
        saving = true
        guard !edits.isEmpty else { paint(edit.folder); return }
        core.updateFolders(edit.book, actions:edits) { error in
            if let error { problem = error; saving = false; return }
            let title = ChatFolder.title(name)
            paint(core.folderBook?.folders.first { edit.folder == nil ? $0.name == title : $0.id == edit.folder?.id })
        }
    }

    private func paint(_ folder: ChatFolder?) {
        guard repainted else { dismiss(); return }
        guard let folder else { lost(); return }
        core.setPicture(photo,of:["folder_id":folder.id]) { $0 ? dismiss() : lost() }
    }

    /// The name and the chats are saved by now, or did not change.
    private func lost() {
        guard edits.isEmpty else { dismiss(); core.notice = "The folder is saved, but not its picture. Edit the folder to try again."; return }
        saving = false
        problem = "Couldn’t save the picture. Try again."
    }

    @ViewBuilder private var picture: some View {
        let has = photo != nil || (!bare && edit.folder?.picture.isEmpty == false)
        VStack(spacing:8) {
            FolderIcon(folder:bare ? nil : edit.folder,size:84,draft:photo)
            HStack(spacing:20) {
                PhotosPicker(selection:$picked,matching:.images) { Words(has ? "Change picture" : "Choose picture") }
                if has {
                    Button(words:"Remove picture") { photo = nil; bare = edit.folder?.picture.isEmpty == false }
                }
            }.buttonStyle(.borderless)
        }.frame(maxWidth:.infinity).listRowBackground(Color.clear)
        .task(id:picked) {
            guard let item = picked else { return }
            let next = await item.portrait()
            guard !Task.isCancelled else { return }
            picked = nil
            if let next { photo = next; bare = false; problem = nil } else { problem = "Couldn’t open that picture. Choose another one." }
        }
    }

    var body: some View {
        NavigationStack {
            List {
                if core.sharesFolders { Section { picture } }
                Section {
                    TextField("Folder name", text:$name).submitLabel(.done)
                    if duplicate { Words("Choose a different name.").foregroundStyle(.red) }
                    else if !name.isEmpty && ChatFolder.title(name) == nil { Words("Use 1–80 characters.").foregroundStyle(.red) }
                    if let problem { Text(problem).foregroundStyle(.red) }
                }
                ChatSelectionRows(choices:core.choices + core.linkedChoices,selected:$selected,
                                  note:"Chats in a folder no longer show in the main list.")
                if core.moreChats { MoreChats() }
            }
            .screen("Edit folder",title:ScreenCover.own(edit.folder == nil ? "New folder" : "Edit folder"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() } }
                ToolbarItem(placement:.confirmationAction) {
                    Button(words:"Save") {
                        save()
                    }.disabled(duplicate || saving || ChatFolder.title(name) == nil || (edits.isEmpty && !repainted) || core.editingFolders)
                }
            }
        }
        .onChange(of:core.folderAccount) { _,_ in dismiss() }
    }
}
