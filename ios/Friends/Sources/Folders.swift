import SwiftUI

extension Friends {
    func refreshFolders() {
        let account = folderAccount
        guard ready, supportsFolders, !account.isEmpty else { return }
        call("chat_folders", [:], showResultMessage:false, failure:{ _ in }) { response in
            guard self.folderAccount == account, let book = FolderBook(response),
                  book.revision >= self.folderBook?.revision ?? 0 else { return }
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

/// The person's own folders, above the chats.
struct FolderRows: View {
    @EnvironmentObject private var core: Friends
    let query: String
    let rows: [JSON]
    var body: some View {
        let folders = (core.folderBook?.folders ?? []).filter { query.isEmpty || $0.name.localizedCaseInsensitiveContains(query) }
        ForEach(folders) { folder in
            NavigationLink(value:ChatDestination(folder:folder.id)) {
                HStack(spacing:12) {
                    Image(systemName:"folder.fill").shown().font(.title2).foregroundStyle(.tint)
                        .frame(width:52,height:52).background(Color.accentColor.opacity(0.14),in:Circle())
                    Text(verbatim:folder.name).font(.headline).lineLimit(1)
                    Spacer()
                    UnreadBadge(count:unread(folder))
                }
            }.listRowBackground(Color.clear)
        }
    }
    private func unread(_ folder: ChatFolder) -> Int {
        rows.filter { folder.ids.contains($0.text("conversation_id")) && !$0.flag("muted") }
            .reduce(0) { $0 + (($1["unread_count"] as? Int) ?? ($1.flag("unread") ? 1 : 0)) }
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
    var body: some View {
        List {
            if let book = core.folderBook {
                Section {
                    Button { editor = FolderEdit(book:book) } label: { Label("New folder", systemImage:"folder.badge.plus").shown() }
                    ForEach(book.folders) { folder in
                        Button { editor = FolderEdit(book:book, folder:folder, selected:folder.ids) } label: {
                            HStack {
                                Image(systemName:"folder").shown()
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
                } footer: {
                    Words("Folders organize chats on this device. Deleting a folder keeps its chats.")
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
        } message: { _ in Text("Your chats will stay in place.") }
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
    @EnvironmentObject private var core: Friends
    @State private var query = ""
    var body: some View {
        let matches = choices.filter { $0.matches(query) }
        Section {
            TextField("Search chats", text:$query).autocorrectionDisabled().textInputAutocapitalization(.never)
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
            if matches.isEmpty { Words("No matching chats").foregroundStyle(.secondary) }
        } header: { Text("Chats · \(selected.filter(core.shows).count) selected") }
    }
}

struct FolderEditor: View {
    let edit: FolderEdit
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @State private var name: String
    @State private var selected: Set<String>
    @State private var problem: String?

    init(edit: FolderEdit) {
        self.edit = edit
        _name = State(initialValue:edit.folder?.name ?? "")
        _selected = State(initialValue:edit.selected)
    }
    private var duplicate: Bool {
        guard let cleaned = ChatFolder.title(name) else { return false }
        return edit.book.folders.contains { $0.id != edit.folder?.id && $0.name.lowercased() == cleaned.lowercased() }
    }
    var body: some View {
        NavigationStack {
            List {
                Section {
                    TextField("Folder name", text:$name).submitLabel(.done)
                    if duplicate { Words("Choose a different name.").foregroundStyle(.red) }
                    else if !name.isEmpty && ChatFolder.title(name) == nil { Words("Use 1–80 characters.").foregroundStyle(.red) }
                    if let problem { Text(problem).foregroundStyle(.red) }
                }
                ChatSelectionRows(choices:core.choices + core.linkedChoices,selected:$selected)
                if core.moreChats { MoreChats() }
            }
            .screen("Edit folder",title:ScreenCover.own(edit.folder == nil ? "New folder" : "Edit folder"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() } }
                ToolbarItem(placement:.confirmationAction) {
                    Button(words:"Save") {
                        let changes = FolderBook.edits(edit.folder,name:name,ids:selected)
                        core.updateFolders(edit.book, actions:changes) { error in
                            if let error { problem = error } else { dismiss() }
                        }
                    }.disabled(duplicate || FolderBook.edits(edit.folder,name:name,ids:selected).isEmpty || core.editingFolders)
                }
            }
        }
        .onChange(of:core.folderAccount) { _,_ in dismiss() }
    }
}
