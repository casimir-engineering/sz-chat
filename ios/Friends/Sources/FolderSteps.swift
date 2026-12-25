import Foundation

/// A folder goes to another place. The place is named by the folders beside it, so that it still fits when the
/// folders have changed on another device meanwhile.
struct FolderStep: Identifiable {
    let id = UUID()
    let folder: String
    /// The folder it is in then.
    var parent: String?
    /// The one that stands before it there, and the one behind it.
    var after: String?
    var before: String?
    /// For the way back, where it was counts.
    var index: Int?
    /// The tab it is in, if that changes: "chats" or an app’s ID.
    var tab: String?
}

extension FolderBook {
    init(_ book: FolderBook, _ folders: [ChatFolder]) {
        revision = book.revision
        canUndo = book.canUndo
        nested = book.nested
        placed = book.placed
        self.folders = Self.ordered(folders)
    }

    /// Every folder is followed by what is in it, as the library lists them.
    private static func ordered(_ folders: [ChatFolder]) -> [ChatFolder] {
        let inside = Dictionary(grouping:folders,by:\.parent)
        func walk(_ parent: String?, _ muted: String?) -> [ChatFolder] {
            (inside[parent] ?? []).flatMap { one -> [ChatFolder] in
                let held = walk(one.id,muted ?? (one.muted ? one.id : nil))
                var now = one
                now.all = held.reduce(one.ids) { $0.union($1.ids) }
                now.mutedIn = muted
                return [now] + held
            }
        }
        return walk(nil,nil)
    }

    /// The folders once the library has done this `place` or `move`.
    func doing(_ action: JSON) -> FolderBook {
        let id = action.text("folder_id"), parent = action.text("parent_id").nonempty
        guard var moved = folder(id), parent.map({ folder($0) != nil && !within(id).contains($0) }) ?? true else { return self }
        moved.parent = parent
        moved.tab = parent == nil ? action.text("tab").nonempty ?? moved.tab : nil
        var rest = folders.filter { $0.id != id }
        let siblings = rest.indices.filter { rest[$0].parent == parent }
        let index = action["index"] as? Int ?? siblings.count
        rest.insert(moved,at:siblings.indices.contains(index) ? siblings[index] : rest.count)
        return FolderBook(self,rest)
    }
}

extension Friends {
    /// What the library is told for this step. Nil if the folder or its place is gone.
    func action(_ step: FolderStep, in book: FolderBook) -> JSON? {
        guard let folder = book.folder(step.folder), step.parent.map({ book.folder($0) != nil && !book.within(folder.id).contains($0) }) ?? true else { return nil }
        let beside = book.inside(step.parent).filter { $0.id != folder.id }
        func place(_ id: String?) -> Int? { id.flatMap { id in beside.firstIndex { $0.id == id } } }
        let index = step.index ?? place(step.before) ?? place(step.after).map { $0 + 1 }
            // The last one under its heading.
            ?? step.tab.flatMap { tab in beside.lastIndex { tabName(self.tab(of:$0,in:book)?.id) == tab }.map { $0 + 1 } } ?? beside.count
        guard book.nested else { return ["op":"move","folder_id":folder.id,"index":min(index,beside.count)] }
        return FolderBook.place(folder.id,step.parent,min(index,beside.count),tab:step.tab)
    }

    func doing(_ step: FolderStep, in book: FolderBook) -> FolderBook {
        guard let action = action(step,in:book) else { return book }
        return staying(book,[action]).reduce(book) { $0.doing($1) }
    }
}

/// The steps that the library hasn’t confirmed yet. They show at once and are sent one after the other, also when the page is closed.
final class FolderSteps: ObservableObject {
    static let shared = FolderSteps()
    @Published private var waiting = [FolderStep]()
    private var account = ""
    private var sending: UUID?
    /// Which bar tells of the step that is sent now or later.
    private var bars = [UUID:UUID]()

    /// The folders as the person has put them.
    func book(_ core: Friends) -> FolderBook? {
        guard let book = core.folderBook, account == core.folderAccount else { return core.folderBook }
        return waiting.reduce(book) { core.doing($1,in:$0) }
    }

    func add(_ step: FolderStep, _ core: Friends) {
        guard let book = book(core), let folder = book.folder(step.folder) else { return }
        belong(to:core.folderAccount)
        let was = core.tab(of:folder,in:book), now = core.doing(step,in:book)
        guard let moved = now.folder(folder.id) else { return }
        let words: String
        if moved.parent != folder.parent, let into = now.folder(moved.parent) { words = "Moved to “\(into.name)”" }
        else if moved.parent == nil, core.tab(of:moved,in:now)?.id != was?.id { words = "Moved to “\(core.tab(of:moved,in:now)?.name ?? "Chats")”" }
        else if moved.parent != folder.parent, let from = book.folder(folder.parent) { words = "Moved out of “\(from.name)”" }
        else { words = "Order changed" }
        // Without a choice of the person before, it goes back to the tab where it was seen; from a folder it needs none.
        let tab = folder.parent != nil || moved.parent == nil && moved.tab == folder.tab ? nil
            : folder.tab ?? (moved.parent == nil ? core.tabName(was?.id) : nil)
        let back = FolderStep(folder:folder.id,parent:folder.parent,index:book.inside(folder.parent).firstIndex(of:folder),tab:tab)
        waiting.append(step)
        let change = FolderChange(words:words,undo:{ [weak self, weak core] in
            guard let self, let core, account == core.folderAccount else { return }
            waiting.append(back)
            send(core)
        })
        bars[step.id] = change.id
        ListNotes.shared.change = change
        send(core)
    }

    private func belong(to account: String) {
        guard self.account != account else { return }
        self.account = account
        waiting = []
        bars = [:]
        sending = nil
    }

    /// The library is gone, and with it the answer to what was sent.
    func pause() { sending = nil }

    /// The folders are there again. What had no answer is sent once more: if it did arrive, it changes nothing.
    func resume(_ core: Friends) {
        guard !waiting.isEmpty else { return }
        belong(to:core.folderAccount)
        send(core)
    }

    private func send(_ core: Friends, again: Bool = false) {
        guard sending == nil, let step = waiting.first, account == core.folderAccount else { return }
        // Another change is on its way.
        guard !core.editingFolders else {
            DispatchQueue.main.asyncAfter(deadline:.now() + 0.1) { [weak self, weak core] in if let core { self?.send(core,again:again) } }
            return
        }
        let turn = UUID()
        func done(_ failed: String?) {
            guard sending == turn else { return }
            sending = nil
            waiting.removeAll { $0.id == step.id }
            let bar = bars.removeValue(forKey:step.id), notes = ListNotes.shared
            if let failed {
                // The bar of a later step stays, with its Undo.
                if let shown = notes.change, shown.id != bar { notes.failed = FolderChange(words:failed) } else { notes.change = FolderChange(words:failed) }
            }
            send(core)
        }
        sending = turn
        guard let book = core.folderBook, let action = core.action(step,in:book) else { done("Your folders have just changed. Try again."); return }
        core.updateFolders(book,actions:[action],conflict:{ [weak self] in
            guard let self, sending == turn else { return }
            if again { done("Your folders have just changed. Try again."); return }
            sending = nil
            send(core,again:true)
        }) { done($0 == nil ? nil : "Couldn’t move the folder. Try again.") }
    }
}
