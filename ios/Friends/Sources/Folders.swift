import SwiftUI

extension Friends {
    func refreshFolders(then: @escaping () -> Void = {}) {
        let account = folderAccount
        guard ready, supportsFolders, !account.isEmpty else { then(); return }
        call("chat_folders", [:], showResultMessage:false, failure:{ _ in
            defer { then() }
            if self.folderAccount == account { self.foldersFailed = true }
        }) { response in
            defer { then() }
            guard self.folderAccount == account else { return }
            guard let book = FolderBook(response,nested:self.nestsFolders,placed:self.placesFolders) else { self.foldersFailed = true; return }
            guard book.revision >= self.folderBook?.revision ?? 0 else { return }
            self.folderBook = book
        }
    }

    func updateFolders(_ book: FolderBook, actions: [JSON] = [], undo: Bool = false, new: Set<String> = [],
                       done: @escaping (String?) -> Void) {
        let account = folderAccount
        guard !editingFolders, !account.isEmpty, self.folderBook == book, ready, supportsFolders else {
            done("Folders changed. Review your selection.")
            return
        }
        var fields: JSON = ["revision":book.revision]
        if !undo {
            fields["agent"] = false
            fields["actions"] = staying(book,actions,new:new)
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
            guard let next = FolderBook(result,nested:self.nestsFolders,placed:self.placesFolders) else {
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
            HStack(spacing:21) {
                tab(nil)
                ForEach(apps) { tab($0) }
            }.padding(.horizontal)
        }.scrollIndicators(.hidden).frame(maxWidth:.infinity,alignment:.leading).background(.bar)
            .coveredSheet(item:$about) { LinkSheet(app:$0) }
    }
    private func tab(_ app: LinkedApp?) -> some View {
        let active = appID == app?.id
        let unread = app.map { $0.unread + core.ownUnread($0.id) } ?? 0
        let link = app.flatMap { core.link($0.id) }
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
                    UnreadBadge(count:unread)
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
        }.accessibilityLabel(app.map { unread > 0 ? "\($0.name), \(unread) unread" + state : $0.name + state } ?? "Chats")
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
    var pinned = false
    /// While chats are selected, a tap selects the folder too, and there is no page.
    var info: (() -> Void)?

    static func time(_ row: JSON) -> Int { (row["timestamp_ms"] as? NSNumber)?.intValue ?? 0 }
    static func newest(_ chats: [JSON]) -> JSON? {
        chats.max { time($0) < time($1) }.flatMap { time($0) > 0 ? $0 : nil }
    }
    /// The chat’s name and its newest message, which may name the same person already.
    private static func preview(_ row: JSON) -> Text {
        let title = row.text("title"), text = MessageWords.preview(row.text("subtitle"))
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
        if let info {
            NavigationLink(value:ChatDestination(folder:folder.id)) { line }.rowPage("Folder settings",info).chatLine(pinned:pinned)
        } else { line }
    }

    private var line: some View {
        let newest = Self.newest(chats)
        let unread = Self.unread(chats.filter { !$0.flag("muted") })
        return ChatLine(time:newest?.text("time_label") ?? "",pinned:pinned) {
            RowPicture(open:info) { FolderIcon(folder:folder,size:60,marked:true) }
        } title: {
            FolderTitle(folder.name).font(.callout.weight(.semibold)).lineLimit(1)
            if folder.quiet {
                Image(systemName:"bell.slash.fill").shown().font(.caption).foregroundStyle(.tertiary).accessibilityLabel("Muted")
            }
        } message: {
            if !path.isEmpty {
                Text(verbatim:path).foregroundStyle(.secondary).lineLimit(1).truncationMode(.head)
            } else if let newest { Self.preview(newest) }
            else if !folder.all.contains(where:Friends.shared.shows) { Words("No chats").foregroundStyle(.secondary) }
        } signs: {
            if chats.contains(where:{ $0.flag("mentioned") }) {
                Image(systemName:"at").shown().font(.subheadline.bold()).foregroundStyle(.tint).accessibilityLabel("You were mentioned")
            }
            UnreadBadge(count:unread > 0 ? unread : Self.unread(chats),quiet:unread == 0)
        }
    }
}

struct FolderEdit: Identifiable {
    let id = UUID()
    let book: FolderBook
    var selected: Set<String> = []
    /// The folder the new one goes into.
    var parent: String?
    /// The linked app in whose tab the new one is to be. With an older library only its chats go into it, and at least one.
    var app: LinkedApp?
    /// The tab, where the library keeps it.
    var tab: String?
}

struct FolderManager: View {
    @EnvironmentObject private var core: Friends
    @State private var editor: FolderEdit?
    @State private var shown: String?
    @State private var deleting = [ChatFolder]()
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
                            Button(role:.destructive) { deleting = [folder] } label: { Label("Delete",systemImage:"trash").shown() }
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
        .modifier(DeleteFolders(folders:$deleting) { problem = $0 })
        .modifier(FolderNote())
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
    var note: String?
    /// Ticked for good, and named as such.
    var allowed = Set<String>()
    @EnvironmentObject private var core: Friends
    @State private var query = ""
    var body: some View {
        let matches = choices.filter { $0.matches(query) }
        Section {
            PickSearch(query:$query,count:choices.count,prompt:"Search chats")
            if !matches.isEmpty {
                let ids = Set(matches.map(\.id)).subtracting(allowed)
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
                        let before = allowed.contains(chat.id), active = before || selected.contains(chat.id)
                        Image(systemName:active ? "checkmark.circle.fill" : "circle").shown()
                            .font(.title2).foregroundStyle(active && !before ? Color.accentColor : .secondary)
                        Avatar(row:chat.row)
                        VStack(alignment:.leading,spacing:2) {
                            Text(name:chat.title).foregroundStyle(Color.primary).lineLimit(2)
                            if before { Words("Already allowed").font(.footnote).foregroundStyle(Color.secondary) }
                        }.alignmentGuide(.listRowSeparatorLeading) { $0[.leading] }
                        Spacer()
                    }.contentShape(Rectangle())
                }.disabled(allowed.contains(chat.id)).accessibilityAddTraits(allowed.contains(chat.id) || selected.contains(chat.id) ? .isSelected : [])
            }
            if matches.isEmpty && !query.isEmpty { NothingFound() }
        } header: { Text("Chats · \(selected.filter(core.shows).count) selected") }
        footer: { if let note { Text(verbatim:note) } }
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
        let edits = FolderBook.edits(nil,name:name,ids:selected,parent:edit.parent,tab:edit.tab)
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
                footer: { if edit.app != nil, edit.tab == nil, selected.isEmpty { Words("Choose at least one chat.") } }
                FolderChats(selected:$selected,app:edit.app,only:edit.tab == nil,
                            tab:edit.app ?? (edit.tab == nil ? core.tab(new:selected,in:core.folderBook?.folder(edit.parent)) : nil))
            }
            .screen("New folder").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() } }
                ToolbarItem(placement:.confirmationAction) {
                    Button(words:"Save",action:save).disabled(saving || !FolderName.fits(name,edit.book,own:nil) || core.editingFolders || edit.app != nil && edit.tab == nil && selected.isEmpty)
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
    @State private var deleting = [ChatFolder]()
    @State private var problem: String?
    @State private var saving = false
    @State private var moving: FolderMove?
    /// The folder that mutes this one.
    @State private var outer: String?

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
                        FolderPicture(name:folder.name,path:folder.picture,own:!folder.picture.isEmpty,picture:{ FolderIcon(folder:folder,size:$0) }) {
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
                        Button { moving = FolderMove(folders:[folder]) } label: {
                            VStack(alignment:.leading,spacing:2) {
                                Words("Move to folder")
                                if folder.parent != nil {
                                    Text(verbatim:"Now in " + book.path(folder)).font(.subheadline).foregroundStyle(Color.secondary)
                                }
                            }
                        }
                    }
                }
                MuteFolder(folder:folder) { outer = $0 }
                Section { Button(words:"Delete folder",role:.destructive) { deleting = [folder] } }
                FolderChats(selected:$selected,app:core.tab(of:folder),tab:core.tab(of:folder,with:selected))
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
        .coveredSheet(item:$moving) { FolderMover(what:$0) { _ in } }
        .navigationDestination(item:$outer) { id in FolderSettings(id:id) { outer = nil } }
        .modifier(DeleteFolders(folders:$deleting) { error in if let error { problem = error } else { done() } })
        .onChange(of:folder,initial:true) { _,folder in if before == nil, let folder { start(folder) } }
        .onChange(of:folder == nil && core.folderBook != nil) { _,gone in if gone { done() } }
    }
}

private struct FolderPicture<Picture: View>: View {
    let name: String
    /// A photo that is saved already. A tap shows it large.
    var path = ""
    let own: Bool
    let picture: (CGFloat) -> Picture
    let save: (ProfilePhoto?, @escaping (Bool) -> Void) -> Void
    @State private var changing = false

    var body: some View {
        RoundPicture(path:path,name:name,size:96,change:{ changing = true }) { picture(96) }
            .frame(maxWidth:.infinity).listRowBackground(Color.clear)
            .coveredSheet(isPresented:$changing) { PictureSheet(place:.folder(name),own:own,picture:picture,save:save) }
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
    /// The app in whose tab the folder is. Its chats come first.
    var app: LinkedApp?
    var only = false
    /// The tab it will be in with the chosen chats.
    let tab: LinkedApp?
    @EnvironmentObject private var core: Friends

    private var note: String? {
        let nothing: Set<String> = [tab.map { "app:\($0.id):" } ?? "chat"]
        return core.lists(selected.isEmpty ? nothing : selected,tab).map { "Chats in a folder no longer show \($0)." }
    }

    var body: some View {
        let its = app.map { app in core.linkedChoices.filter { LinkedChat.inApp($0.id,app.id) } } ?? []
        let first = Set(its.map(\.id))
        ChatSelectionRows(choices:only && app != nil ? its : its + core.choices + core.channelChoices + core.linkedChoices.filter { !first.contains($0.id) },
                          selected:$selected,note:note)
        if core.moreChats { MoreChats() }
    }
}
