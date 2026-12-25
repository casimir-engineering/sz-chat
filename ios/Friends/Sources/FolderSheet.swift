import SwiftUI

/// What was just done with folders or chats, with the way back.
struct FolderChange: Equatable {
    let id = UUID()
    let words: String
    /// Undoes it. A folder made by it goes by its name, as its number comes from the library.
    var back: [JSON] = []
    var made: String?
    /// Undoes what this device keeps itself, instead of folders.
    var local: ((inout ChatState) -> Void)?
    /// Undoes it in its own way.
    var undo: (() -> Void)?
    var undoes: Bool { !back.isEmpty || made != nil || local != nil || undo != nil }
    static func == (a: FolderChange, b: FolderChange) -> Bool { a.id == b.id }

    static func words(_ added: [String], _ removed: [String]) -> String {
        switch (added.count,removed.count) {
        case (1,0): return "Added to “\(added[0])”"
        case (0,1): return "Removed from “\(removed[0])”"
        case (_,0): return "Added to \(added.count) folders"
        case (0,_): return "Removed from \(removed.count) folders"
        default: return "Folders changed"
        }
    }
}

/// In which folders one or more chats are. Nothing changes before Done.
struct FolderSheet: View {
    let chats: Set<String>
    /// The chat’s name, or how many.
    let title: String
    /// Where a new folder goes.
    var tab: String?
    let done: (FolderChange?) -> Void
    /// Opens the page for a new folder with these chats.
    let create: () -> Void
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""
    @State private var ticks = [String:Bool]()
    @State private var problem: String?

    /// Nil when only some of the chats are in it.
    private func inside(_ folder: ChatFolder) -> Bool? {
        if let tick = ticks[folder.id] { return tick }
        let there = folder.ids.intersection(chats).count
        return there == 0 ? false : there == chats.count ? true : nil
    }

    private func save(new: String? = nil, _ after: @escaping () -> Void) {
        guard let book = core.folderBook else { return }
        var actions = [JSON](), back = [JSON](), added = [String](), removed = [String]()
        for folder in book.folders {
            guard let tick = ticks[folder.id] else { continue }
            let ids = (tick ? chats.subtracting(folder.ids) : chats.intersection(folder.ids)).sorted()
            guard !ids.isEmpty else { continue }
            actions.append(["op":tick ? "add" : "remove","folder_id":folder.id,"chat_ids":ids])
            back.append(["op":tick ? "remove" : "add","folder_id":folder.id,"chat_ids":ids])
            if tick { added.append(folder.name) } else { removed.append(folder.name) }
        }
        if let new { actions += FolderBook.edits(nil,name:new,ids:chats,tab:tab); added.append(new) }
        guard !actions.isEmpty else { done(nil); after(); return }
        problem = nil
        core.updateFolders(book,actions:actions) { error in
            if let error { problem = error; return }
            done(FolderChange(words:FolderChange.words(added,removed),back:back,made:new))
            after()
        }
    }

    var body: some View {
        NavigationStack {
            List {
                let folders = core.folderBook?.folders ?? []
                let shown = folders.filter { PickMatch.matches(query,$0.name) }
                let typed = ChatFolder.title(query)
                Section {
                    if let problem { Text(problem).foregroundStyle(.red) }
                    if shown.isEmpty, let typed {
                        Button { save(new:typed) { dismiss() } } label: { Label("New folder “\(typed)”",systemImage:"folder.badge.plus") }
                    } else {
                        Button { save { create() } } label: { Label("New folder",systemImage:"folder.badge.plus").shown() }
                    }
                    ForEach(shown) { row($0) }
                } header: { Text(verbatim:title).textCase(nil) }
            }
            .disabled(core.editingFolders)
            .searchable(text:$query,placement:.navigationBarDrawer(displayMode:.always),prompt:ScreenCover.own("Search folders"))
            .screen("Add to folder").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement:.confirmationAction) { Button(words:"Done") { save { dismiss() } }.disabled(core.editingFolders) } }
        }
        .onChange(of:core.folderAccount) { _,_ in dismiss() }
    }

    private func row(_ folder: ChatFolder) -> some View {
        let state = inside(folder)
        let count = folder.ids.filter(core.shows).count
        let path = core.folderBook?.path(folder) ?? ""
        return Button { ticks[folder.id] = state != true } label: {
            HStack(spacing:12) {
                FolderIcon(folder:folder,size:40,marked:true)
                VStack(alignment:.leading,spacing:2) {
                    FolderTitle(folder.name).foregroundStyle(Color.primary).lineLimit(2)
                    HStack(spacing:0) {
                        if !path.isEmpty { Text(verbatim:path).truncationMode(.head); Text(verbatim:" · ").shown() }
                        Text(count == 0 ? "No chats" : count == 1 ? "1 chat" : "\(count) chats").shown().fixedSize()
                    }.font(.subheadline).foregroundStyle(Color.secondary).lineLimit(1)
                }
                Spacer()
                Image(systemName:state == nil ? "minus.square.fill" : state == true ? "checkmark.square.fill" : "square").shown()
                    .font(.title2).foregroundStyle(state == false ? Color.secondary : .accentColor)
            }.contentShape(Rectangle())
        }
        .accessibilityElement(children:.combine)
        .accessibilityValue(state == nil ? "Some of the chats" : "").accessibilityAddTraits(state == true ? .isSelected : [])
    }
}

/// Said by whichever list is on screen.
final class ListNotes: ObservableObject {
    static let shared = ListNotes()
    @Published var change: FolderChange? {
        didSet {
            guard let change, change != oldValue else { return }
            UIAccessibility.post(notification:.announcement,argument:change.words)
            DispatchQueue.main.asyncAfter(deadline:.now() + 5) { [weak self] in if self?.change == change { self?.change = nil } }
        }
    }
    /// What failed while the bar tells of something newer. It stands above it.
    @Published var failed: FolderChange? {
        didSet {
            guard let failed, failed != oldValue else { return }
            UIAccessibility.post(notification:.announcement,argument:failed.words)
            DispatchQueue.main.asyncAfter(deadline:.now() + 5) { [weak self] in if self?.failed == failed { self?.failed = nil } }
        }
    }
}

/// For five seconds at the bottom of the list.
struct FolderNote: ViewModifier {
    /// Room beside it, where the Assistant’s button is.
    var side: CGFloat = 72
    @ObservedObject private var notes = ListNotes.shared
    @EnvironmentObject private var core: Friends

    private func undo(_ change: FolderChange) {
        notes.change = nil
        if let undo = change.undo { undo(); return }
        if let local = change.local { core.edit(local); return }
        guard let book = core.folderBook else { return }
        let made = change.made.flatMap { name in book.folders.first { $0.name == name } }
        let known = change.back.filter { $0.text("op") == "restore" || book.folder($0.text("folder_id")) != nil }.map { action in
            // The folder it was in can be gone since.
            guard action["parent_id"] != nil, book.folder(action.text("parent_id")) == nil else { return action }
            return FolderBook.place(action.text("folder_id"),nil)
        }
        let actions = known + (made.map { [["op":"delete","folder_id":$0.id]] } ?? [])
        guard !actions.isEmpty else { return }
        core.updateFolders(book,actions:actions) { if let error = $0 { core.notice = error } }
    }

    func body(content: Content) -> some View {
        content.overlay(alignment:.bottom) {
            VStack(spacing:8) {
                if let failed = notes.failed { bar(failed) }
                if let change = notes.change { bar(change) }
            }.padding(.leading,16).padding(.trailing,side).padding(.bottom,16)
        }.animation(.snappy(duration:0.25),value:notes.change).animation(.snappy(duration:0.25),value:notes.failed)
    }

    private func bar(_ change: FolderChange) -> some View {
        HStack {
            Text(verbatim:change.words).lineLimit(change.undoes ? 2 : 4).padding(.vertical,change.undoes ? 0 : 9)
            Spacer()
            if change.undoes { Button(words:"Undo") { undo(change) }.bold().frame(minHeight:44) }
        }
        .font(.subheadline).padding(.horizontal,16).padding(.vertical,3)
        .background(.regularMaterial,in:RoundedRectangle(cornerRadius:14)).shadow(color:.black.opacity(0.15),radius:6,y:2)
        .transition(.move(edge:.bottom).combined(with:.opacity))
    }
}
