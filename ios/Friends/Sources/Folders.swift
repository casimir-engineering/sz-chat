import SwiftUI

extension Friends {
    func refreshFolders() {
        let account = folderAccount
        guard ready, supportsFolders, !account.isEmpty else { return }
        call("chat_folders", [:], showResultMessage:false, failure:{ _ in
            if self.folderAccount == account { self.foldersFailed = true }
        }) { response in
            guard self.folderAccount == account else { return }
            guard let book = FolderBook(response,nested:self.nestsFolders) else { self.foldersFailed = true; return }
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
            // The library says these for the person.
            let said = ["folder_loop","name_taken","not_found"].contains(error.text("code")) ? error.text("message").nonempty : nil
            done(stale ? "Folders changed. Reopen to review." : said ?? "Couldn’t save. Check folder names and chats.")
        }) { result in
            guard self.folderAccount == account else { return }
            self.editingFolders = false
            guard let next = FolderBook(result,nested:self.nestsFolders) else {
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
    @EnvironmentObject private var core: Friends
    let apps: [LinkedApp]
    @Binding var appID: String?
    /// The app whose connection is looked at.
    @Binding var about: LinkedApp?
    @Namespace private var underline
    @Environment(\.accessibilityReduceMotion) private var reduced
    var body: some View {
        ScrollView(.horizontal) {
            // The dots change with time alone, too.
            TimelineView(.periodic(from:.now,by:15)) { time in
                HStack(spacing:21) {
                    tab(nil,time.date)
                    ForEach(apps) { tab($0,time.date) }
                }.padding(.horizontal)
            }
        }.scrollIndicators(.hidden).frame(maxWidth:.infinity,alignment:.leading).background(.bar)
            .coveredSheet(item:$about) { LinkSheet(app:$0) }
    }
    private func tab(_ app: LinkedApp?, _ now: Date) -> some View {
        let active = appID == app?.id
        let link = app.flatMap { core.link($0.id,now:now) }
        let state = link.map { ", " + $0.title.lowercased() } ?? ""
        return Button {
            withAnimation(reduced ? nil : .snappy(duration:0.22)) { appID = app?.id }
        } label: {
            HStack(spacing:6) {
                if let app {
                    AppIcon(name:app.name,size:20,icon:app.icon)
                        .overlay(alignment:.bottomTrailing) { if let link { LinkDot(state:link).offset(x:5,y:4) } }
                        .padding(.trailing,link == nil ? 0 : 3)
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
        }.accessibilityLabel(app.map { $0.unread > 0 ? "\($0.name), \($0.unread) unread" + state : $0.name + state } ?? "Chats")
            .accessibilityAddTraits(active ? .isSelected : [])
            // Around the dot. On another tab a green one just belongs to the tab.
            .overlay(alignment:.leading) {
                if let app, let link, link.kind != .needsYou, active || link.kind != .ok {
                    Color.clear.frame(width:44,height:44).contentShape(Rectangle()).offset(x:-3)
                        .onTapGesture { appID = app.id; about = app }
                        .accessibilityElement().accessibilityLabel("About the connection").accessibilityAddTraits(.isButton)
                }
            }
    }
}

/// A folder in the main list stands for its chats, which show nowhere else in it.
struct FolderRow: View {
    let folder: ChatFolder
    /// Those that aren’t archived.
    let chats: [JSON]
    /// The folders it is in, where it isn’t shown inside them.
    var path = ""
    /// Nil where a folder can’t be in another one.
    var move: (() -> Void)?
    let info: () -> Void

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
                RowPicture(open:info) { FolderIcon(folder:folder,size:52) }
                VStack(alignment:.leading,spacing:4) {
                    HStack {
                        FolderTitle(folder.name).font(.headline).lineLimit(1)
                        Spacer()
                        Text(verbatim:newest?.text("time_label") ?? "").shown().font(.caption).foregroundStyle(.secondary)
                    }
                    HStack {
                        if !path.isEmpty {
                            Text(verbatim:path).font(.subheadline).foregroundStyle(.secondary).lineLimit(1).truncationMode(.head)
                        } else if let newest {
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
        }.rowPage("Folder settings",info)
            .contextMenu {
                if let move { Button(action:move) { Label("Move to folder",systemImage:"folder.badge.gearshape").shown() } }
                Button(action:info) { Label("Edit folder",systemImage:"folder").shown() }
            }
            .listRowBackground(Color.clear)
    }
}

struct FolderEdit: Identifiable {
    let id = UUID()
    let book: FolderBook
    var selected: Set<String> = []
    /// The folder the new one goes into.
    var parent: String?
    /// The linked app in whose tab the new one is to be: only its chats go into it, and at least one.
    var app: LinkedApp?
}

struct FolderManager: View {
    @EnvironmentObject private var core: Friends
    @State private var editor: FolderEdit?
    @State private var shown: String?
    @State private var deleting: ChatFolder?
    @State private var problem: String?
    @State private var query = ""
    /// Shows a folder where it was again, after a drop that changed nothing.
    @State private var drops = 0
    var body: some View {
        List {
            if let book = core.folderBook {
                let shown = book.folders.filter { PickMatch.matches(query,$0.name) }
                Section {
                    Button { editor = FolderEdit(book:book) } label: { Label("New folder", systemImage:"folder.badge.plus").shown() }
                    PickSearch(query:$query,count:book.folders.count)
                    if shown.isEmpty && !query.isEmpty { NothingFound() }
                    ForEach(shown) { folder in
                        Button { self.shown = folder.id } label: {
                            HStack {
                                FolderIcon(folder:folder,size:32)
                                VStack(alignment:.leading,spacing:2) {
                                    FolderTitle(folder.name).foregroundStyle(.primary)
                                    if !query.isEmpty, folder.parent != nil {
                                        Text(verbatim:book.path(folder)).font(.subheadline).foregroundStyle(.secondary).lineLimit(1).truncationMode(.head)
                                    }
                                }
                                Spacer()
                                Text(folder.ids.filter(core.shows).count.formatted()).foregroundStyle(.secondary)
                                Image(systemName:"chevron.right").shown().font(.caption.bold()).foregroundStyle(.tertiary)
                            }.padding(.leading,query.isEmpty ? CGFloat(min(book.above(folder).count,6)) * 20 : 0)
                        }
                        .swipeActions {
                            Button(role:.destructive) { deleting = folder } label: { Label("Delete",systemImage:"trash").shown() }
                        }
                    }
                    .onMove { indices, to in
                        guard let from = indices.first, indices.count == 1 else { return }
                        guard let action = book.moved(from,to) else { drops += 1; return }
                        core.updateFolders(book, actions:[action]) { problem = $0; if $0 != nil { drops += 1 } }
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
        .id(drops)
        .disabled(core.editingFolders)
        .screen("Chat folders").navigationBarTitleDisplayMode(.inline)
        .scanButton()
        .toolbar { if (core.folderBook?.folders.count ?? 0) > 1 { EditButton() } }
        .coveredSheet(item:$editor) { FolderEditor(edit:$0) }
        .navigationDestination(item:$shown) { id in FolderSettings(id:id) { shown = nil } }
        .modifier(DeleteFolder(folder:$deleting) { problem = $0 })
    }
}

private struct DeleteFolder: ViewModifier {
    @Binding var folder: ChatFolder?
    let done: (String?) -> Void
    @EnvironmentObject private var core: Friends

    func body(content: Content) -> some View {
        content.alert("Delete “\(folder?.name ?? "")”?",isPresented:Binding(get:{ folder != nil },set:{ if !$0 { folder = nil } }),presenting:folder) { folder in
            Button("Delete folder",role:.destructive) {
                guard let book = core.folderBook, book.folder(folder.id) != nil else { return }
                core.updateFolders(book,actions:[["op":"delete","folder_id":folder.id]],done:done)
            }
            Button("Cancel",role:.cancel) {}
        } message: { folder in
            let filled = core.folderBook?.inside(folder.id).isEmpty == false
            // An app’s chats were never in the main list.
            let back = !folder.ids.allSatisfy(LinkedChat.isRef)
            if !folder.ids.isEmpty, let app = core.tab(of:folder) {
                Text(filled ? "Its chats and the folders in it stay. The chats show under “\(app.name)” again, unless they’re in another folder."
                     : "Its chats stay. They show under “\(app.name)” again, unless they’re in another folder.")
            } else if filled { Text(back ? "Its chats and the folders in it stay. The chats show in the main list again, unless they’re in another folder." : "Its chats and the folders in it stay.") }
            else { Text(back ? "Its chats stay. They show in the main list again, unless they’re in another folder." : "Its chats stay.") }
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
                        Text(verbatim:chat.title).foregroundStyle(Color.primary).lineLimit(2)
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
    let title: String
}

/// Asks for the name, the picture and the chats of a new folder.
struct FolderEditor: View {
    let edit: FolderEdit
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var selected: Set<String>
    @State private var problem: String?
    @State private var photo: ProfilePhoto?
    @State private var saving = false

    init(edit: FolderEdit) {
        self.edit = edit
        _selected = State(initialValue:edit.selected)
    }

    private func save() {
        let edits = FolderBook.edits(nil,name:name,ids:selected,parent:edit.parent)
        // The first try can have made the folder without its picture.
        if let folder = core.folderBook?.folders.first(where:{ $0.name == ChatFolder.title(name) }) { paint(folder); return }
        saving = true
        core.updateFolders(core.folderBook ?? edit.book,actions:edits) { error in
            if let error { problem = error; saving = false; return }
            paint(core.folderBook?.folders.first { $0.name == ChatFolder.title(name) })
        }
    }

    private func paint(_ folder: ChatFolder?) {
        guard let photo else { dismiss(); return }
        let lost = { dismiss(); core.notice = "The folder is saved, but not its picture. Edit the folder to try again." }
        guard let folder else { lost(); return }
        core.setPicture(photo,of:["folder_id":folder.id]) { $0 ? dismiss() : lost() }
    }

    var body: some View {
        NavigationStack {
            List {
                if core.sharesFolders {
                    Section { FolderPicture(name:name,own:photo != nil,picture:{ FolderIcon(folder:nil,size:$0,draft:photo) }) { photo = $0; $1(true) } }
                }
                Section {
                    FolderName(name:$name,book:edit.book,own:nil)
                    if let problem { Text(problem).foregroundStyle(.red) }
                } header: { if let parent = core.folderBook?.folder(edit.parent) { Text(verbatim:"In “\(parent.name)”").textCase(nil) } }
                footer: { if let app = edit.app { Text(selected.isEmpty ? "Choose at least one chat." : "Chats in a folder no longer show under “\(app.name)”.") } }
                FolderChats(selected:$selected,app:edit.app)
            }
            .screen("New folder").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() } }
                ToolbarItem(placement:.confirmationAction) {
                    Button(words:"Save",action:save).disabled(saving || !FolderName.fits(name,edit.book,own:nil) || core.editingFolders || edit.app != nil && selected.isEmpty)
                }
            }
        }
        .onChange(of:core.folderAccount) { _,_ in dismiss() }
    }
}

/// The page behind a folder’s picture. The picture changes at once, the name and the chats with Save.
struct FolderSettings: View {
    let id: String
    /// Once the folder is gone.
    let done: () -> Void
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    /// As it was when this page opened or was last saved. Changes from another device don’t count as made here.
    @State private var before: ChatFolder?
    @State private var name = ""
    @State private var selected = Set<String>()
    @State private var deleting: ChatFolder?
    @State private var problem: String?
    @State private var saving = false
    @State private var moving: ChatFolder?

    private var changed: Bool { before.map { name != $0.name || selected != $0.ids } ?? false }

    private func start(_ folder: ChatFolder) {
        name = folder.name
        selected = folder.ids
        before = folder
    }

    private func save() {
        guard let book = core.folderBook, let now = book.folder(id), let before else { return }
        let ids = now.ids.union(selected.subtracting(before.ids)).subtracting(before.ids.subtracting(selected))
        let edits = FolderBook.edits(now,name:name == before.name ? now.name : name,ids:ids)
        guard !edits.isEmpty else { dismiss(); return }
        saving = true
        problem = nil
        core.updateFolders(book,actions:edits) { error in
            saving = false
            if let error { problem = error } else { dismiss() }
        }
    }

    var body: some View {
        let folder = core.folderBook?.folder(id)
        List {
            if let folder, let book = core.folderBook, before != nil {
                if core.sharesFolders {
                    Section {
                        FolderPicture(name:folder.name,own:!folder.picture.isEmpty,picture:{ FolderIcon(folder:folder,size:$0) }) {
                            core.setPicture($0,of:["folder_id":id],done:$1)
                        }
                    }
                }
                Section {
                    FolderName(name:$name,book:book,own:id)
                    if let problem { Text(problem).foregroundStyle(.red) }
                }
                if book.nested {
                    Section {
                        Button { moving = folder } label: {
                            VStack(alignment:.leading,spacing:2) {
                                Words("Move to folder")
                                if folder.parent != nil {
                                    Text(verbatim:"Now in " + book.path(folder)).font(.subheadline).foregroundStyle(Color.secondary)
                                }
                            }
                        }
                    }
                }
                Section { Button(words:"Delete folder",role:.destructive) { deleting = folder } }
                FolderChats(selected:$selected)
            }
        }
        .disabled(saving)
        .screen("Edit folder").navigationBarTitleDisplayMode(.inline)
        // What was changed is saved or given up on purpose, not by going back.
        .navigationBarBackButtonHidden(changed)
        .toolbar {
            if changed {
                ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() }.disabled(saving) }
                ToolbarItem(placement:.confirmationAction) {
                    Button(words:"Save",action:save).disabled(saving || core.editingFolders || !(core.folderBook.map { FolderName.fits(name,$0,own:id) } ?? false))
                }
            }
        }
        .coveredSheet(item:$moving) { FolderMover(folder:$0) { _ in } }
        .modifier(DeleteFolder(folder:$deleting) { error in if let error { problem = error } else { done() } })
        .onChange(of:folder,initial:true) { _,folder in if before == nil, let folder { start(folder) } }
        .onChange(of:folder == nil && core.folderBook != nil) { _,gone in if gone { done() } }
    }
}

private struct FolderPicture<Picture: View>: View {
    let name: String
    let own: Bool
    let picture: (CGFloat) -> Picture
    let save: (ProfilePhoto?, @escaping (Bool) -> Void) -> Void
    @State private var changing = false

    var body: some View {
        ChangeablePicture(size:96,change:{ changing = true }) { picture(96) }
            .frame(maxWidth:.infinity).listRowBackground(Color.clear)
            .coveredSheet(isPresented:$changing) { PictureSheet(name:name,own:own,picture:picture,save:save) }
    }
}

private struct FolderName: View {
    @Binding var name: String
    let book: FolderBook
    /// The folder that has this name already.
    let own: String?

    static func fits(_ name: String, _ book: FolderBook, own: String?) -> Bool { ChatFolder.title(name) != nil && !book.has(name,own:own) }

    var body: some View {
        TextField("Folder name",text:$name).submitLabel(.done)
        if book.has(name,own:own) { Words("Choose a different name.").foregroundStyle(.red) }
        else if !name.isEmpty && ChatFolder.title(name) == nil { Words("Use 1–80 characters.").foregroundStyle(.red) }
    }
}

private struct FolderChats: View {
    @Binding var selected: Set<String>
    var app: LinkedApp?
    @EnvironmentObject private var core: Friends
    var body: some View {
        if let app {
            ChatSelectionRows(choices:core.linkedChoices.filter { LinkedChat.inApp($0.id,app.id) },selected:$selected)
        } else {
            ChatSelectionRows(choices:core.choices + core.channelChoices + core.linkedChoices,selected:$selected,note:"Chats in a folder no longer show in the main list.")
        }
        if core.moreChats { MoreChats() }
    }
}
