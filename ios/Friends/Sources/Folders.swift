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

struct FolderTabs: View {
    let folders: [ChatFolder]
    @Binding var selected: String?
    let apps: [LinkedApp]
    @Binding var appID: String?
    @Namespace private var underline
    @Environment(\.accessibilityReduceMotion) private var reduced
    var body: some View {
        ScrollView(.horizontal) {
            HStack(spacing:21) {
                tab("All chats", id:nil)
                ForEach(folders) { tab($0.name, id:$0.id) }
                ForEach(apps) { app in
                    tab(app.name,id:nil,app:app)
                }
            }.padding(.horizontal)
        }.scrollIndicators(.hidden).background(.bar)
    }
    private func tab(_ title: String, id: String?, app: LinkedApp? = nil) -> some View {
        let active = selected == id && appID == app?.id
        return Button {
            withAnimation(reduced ? nil : .snappy(duration:0.22)) { selected = id; appID = app?.id }
        } label: {
            HStack(spacing:5) {
                if app != nil { Image(systemName:"square.stack.fill").font(.caption) }
                Text(verbatim:title).font(.subheadline.weight(.semibold))
                if let app { UnreadBadge(count:app.unread) }
            }
                .foregroundStyle(active ? Color.accentColor : .secondary)
                .frame(minHeight:44)
                .overlay(alignment:.bottom) {
                    if active {
                        Capsule().fill(.tint).frame(height:3).matchedGeometryEffect(id:"active", in:underline)
                    }
                }
        }.accessibilityLabel(title).accessibilityAddTraits(active ? .isSelected : [])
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
                    Button { editor = FolderEdit(book:book) } label: { Label("New folder", systemImage:"folder.badge.plus") }
                    ForEach(book.folders) { folder in
                        Button { editor = FolderEdit(book:book, folder:folder, selected:folder.ids) } label: {
                            HStack {
                                Image(systemName:"folder")
                                Text(verbatim:folder.name).foregroundStyle(.primary)
                                Spacer()
                                Text(folder.ids.count.formatted()).foregroundStyle(.secondary)
                                Image(systemName:"chevron.right").font(.caption.bold()).foregroundStyle(.tertiary)
                            }
                        }
                        .swipeActions {
                            Button(role:.destructive) { deleting = folder } label: { Label("Delete",systemImage:"trash") }
                        }
                    }
                    .onMove { indices, to in
                        guard let from = indices.first, indices.count == 1 else { return }
                        let index = to > from ? to - 1 : to
                        guard index != from else { return }
                        core.updateFolders(book, actions:[["op":"move","folder_id":book.folders[from].id,"index":index]]) { problem = $0 }
                    }
                } footer: {
                    Text("Folders organize chats on this device. Deleting a folder keeps its chats.")
                }
                if let problem { Text(problem).foregroundStyle(.red) }
            } else {
                Button("Reload folders") { core.refreshFolders() }
            }
            if core.supportsPlugins { PluginSettings() }
        }
        .disabled(core.editingFolders)
        .navigationTitle("Chat folders").navigationBarTitleDisplayMode(.inline)
        .toolbar { if (core.folderBook?.folders.count ?? 0) > 1 { EditButton() } }
        .sheet(item:$editor) { FolderEditor(edit:$0) }
        .confirmationDialog("Delete “\(deleting?.name ?? "")”?", isPresented:Binding(
            get:{ deleting != nil }, set:{ if !$0 { deleting = nil } }), titleVisibility:.visible, presenting:deleting) { folder in
            Button("Delete folder", role:.destructive) {
                guard let book = core.folderBook, book.folder(folder.id) == folder else { return }
                core.updateFolders(book, actions:[["op":"delete","folder_id":folder.id]]) { problem = $0 }
            }
        } message: { _ in Text("Your chats will stay in place.") }
    }
}

struct ChatSelectionRows: View {
    let choices: [ChatChoice]
    @Binding var selected: Set<String>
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
                        Image(systemName:active ? "checkmark.circle.fill" : "circle")
                            .font(.title2).foregroundStyle(active ? Color.accentColor : .secondary)
                        Avatar(row:chat.row)
                        Text(verbatim:chat.title).foregroundStyle(.primary).lineLimit(2)
                        Spacer()
                    }.contentShape(Rectangle())
                }.accessibilityAddTraits(selected.contains(chat.id) ? .isSelected : [])
            }
            if matches.isEmpty { Text("No matching chats").foregroundStyle(.secondary) }
        } header: { Text("Chats · \(selected.count) selected") }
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
                    if duplicate { Text("Choose a different name.").foregroundStyle(.red) }
                    else if !name.isEmpty && ChatFolder.title(name) == nil { Text("Use 1–80 characters.").foregroundStyle(.red) }
                    if let problem { Text(problem).foregroundStyle(.red) }
                }
                ChatSelectionRows(choices:core.choices,selected:$selected)
            }
            .navigationTitle(edit.folder == nil ? "New folder" : "Edit folder")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement:.cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement:.confirmationAction) {
                    Button("Save") {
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
