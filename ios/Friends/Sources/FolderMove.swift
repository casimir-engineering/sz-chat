import SwiftUI

extension FolderBook {
    /// The folders directly in this one, or at the top.
    func inside(_ id: String?) -> [ChatFolder] { folders.filter { $0.parent == id } }
    /// The folders it is in, the outermost first.
    func above(_ folder: ChatFolder) -> [ChatFolder] {
        var found: [ChatFolder] = []
        var next = self.folder(folder.parent)
        while let one = next, found.count < folders.count { found.insert(one,at:0); next = self.folder(one.parent) }
        return found
    }
    func path(_ folder: ChatFolder) -> String { above(folder).map(\.name).joined(separator:" › ") }
    /// This folder and all that are in it. Every folder is listed before what it holds.
    func within(_ id: String) -> Set<String> {
        folders.reduce(into:[id]) { found,folder in if let parent = folder.parent, found.contains(parent) { found.insert(folder.id) } }
    }

    static func place(_ id: String, _ parent: String?, _ index: Int? = nil) -> JSON {
        var action: JSON = ["op":"place","folder_id":id]
        if let parent { action["parent_id"] = parent }
        if let index { action["index"] = index }
        return action
    }

    /// The folder at `from` was dropped before the one at `to`, with all that is in it. Nil when it is where it was.
    func moved(_ from: Int, _ to: Int) -> JSON? {
        let folder = folders[from]
        guard nested else {
            let index = to > from ? to - 1 : to
            return index == from ? nil : ["op":"move","folder_id":folder.id,"index":index]
        }
        let own = within(folder.id)
        let above = folders[..<to].filter { !own.contains($0.id) }
        let below = folders[to...].first { !own.contains($0.id) }
        // Between the last folder in another one and the next, both levels fit: it stays in the folder it is in, if it can.
        var levels: [String?] = [nil]
        if let last = above.last {
            // Without the moved one, the folder it is in can be empty, and still have room for it.
            levels = [below, folder].contains { $0?.parent == last.id } ? [last.id] : [last.parent]
            while let level = levels.last!, level != below?.parent { levels.append(self.folder(level)?.parent) }
        }
        let parent = levels.contains(folder.parent) ? folder.parent : levels[0]
        let index = above.filter { $0.parent == parent }.count
        return parent == folder.parent && inside(parent).firstIndex(of:folder) == index ? nil : Self.place(folder.id,parent,index)
    }
}

/// Puts a folder into another one, or takes it out. A tap on a place moves it there; places that can’t be are missing.
struct FolderMover: View {
    let folder: ChatFolder
    let done: (FolderChange) -> Void
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""
    @State private var naming = false
    @State private var name = ""
    @State private var problem: String?

    private func move(_ target: ChatFolder?, made: Bool = false) {
        guard let book = core.folderBook, let now = book.folder(folder.id) else { dismiss(); return }
        let back = FolderBook.place(now.id,now.parent,book.inside(now.parent).firstIndex(of:now))
        let words = target.map { "Moved to “\($0.name)”" } ?? "Moved out of “\(book.above(now).first?.name ?? "")”"
        problem = nil
        core.updateFolders(book,actions:[FolderBook.place(now.id,target?.id)]) { error in
            if let error { problem = error; return }
            done(FolderChange(words:words,back:[back],made:made ? target?.name : nil))
            dismiss()
        }
    }

    /// A new folder where this one is now, and this one into it.
    private func move(new name: String) {
        guard let book = core.folderBook, let now = book.folder(folder.id), let title = ChatFolder.title(name) else { return }
        problem = nil
        core.updateFolders(book,actions:FolderBook.edits(nil,name:title,ids:[],parent:now.parent)) { error in
            if let error { problem = error; return }
            guard let made = core.folderBook?.folders.first(where:{ $0.name == title }) else { return }
            move(made,made:true)
        }
    }

    var body: some View {
        NavigationStack {
            List {
                if let book = core.folderBook, let now = book.folder(folder.id) {
                    let closed = book.within(now.id).union([now.parent].compactMap { $0 })
                    let shown = book.folders.filter { !closed.contains($0.id) && PickMatch.matches(query,$0.name) }
                    let typed = shown.isEmpty && !book.has(query) ? ChatFolder.title(query) : nil
                    Section {
                        if let problem { Text(problem).foregroundStyle(.red) }
                        Button {
                            if let typed { move(new:typed) } else { name = ""; naming = true }
                        } label: {
                            if let typed { Label("New folder “\(typed)”",systemImage:"folder.badge.plus") }
                            else { Label("New folder",systemImage:"folder.badge.plus").shown() }
                        }
                        if query.isEmpty, let outermost = book.above(now).first {
                            Button { move(nil) } label: { Label("Out of “\(outermost.name)”",systemImage:"folder.badge.minus") }
                        }
                        ForEach(shown) { place in
                            Button { move(place) } label: {
                                HStack(spacing:12) {
                                    FolderIcon(folder:place,size:40)
                                    VStack(alignment:.leading,spacing:2) {
                                        Text(verbatim:place.name).foregroundStyle(Color.primary).lineLimit(2)
                                        if place.parent != nil {
                                            Text(verbatim:book.path(place)).font(.subheadline).foregroundStyle(Color.secondary).lineLimit(1).truncationMode(.head)
                                        }
                                    }
                                    Spacer()
                                }.contentShape(Rectangle())
                            }.accessibilityElement(children:.combine)
                        }
                    } header: { Text(verbatim:now.name).textCase(nil) }
                }
            }
            .disabled(core.editingFolders)
            .searchable(text:$query,placement:.navigationBarDrawer(displayMode:.always),prompt:ScreenCover.own("Search folders"))
            .screen("Move to folder").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() }.disabled(core.editingFolders) } }
            .alert("New folder",isPresented:$naming) {
                TextField("Folder name",text:$name)
                Button("Cancel",role:.cancel) {}
                Button("Move here") {
                    if core.folderBook?.has(name) == true { problem = "You already have a folder with this name." }
                    else if ChatFolder.title(name) == nil { problem = "Use 1–80 characters." }
                    else { move(new:name) }
                }
            }
        }
        .onChange(of:core.folderAccount) { _,_ in dismiss() }
    }
}
