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

    static func place(_ id: String, _ parent: String?, _ index: Int? = nil, tab: String? = nil) -> JSON {
        var action: JSON = ["op":"place","folder_id":id]
        if let parent { action["parent_id"] = parent } else if let tab { action["tab"] = tab }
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
        return parent == folder.parent && inside(parent).firstIndex(of:folder) == index ? nil
            // Out of a folder it stays in the tab of that one.
            : Self.place(folder.id,parent,index,tab:folder.parent == nil ? nil : self.above(folder).first?.tab)
    }
}

/// Folders of one place, and chats that go with them.
struct FolderMove: Identifiable {
    let id = UUID()
    let folders: [ChatFolder]
    var chats: Set<String> = []
}

/// Puts folders into another one, or takes them out. A tap on a place moves them there; places that can’t be are missing.
struct FolderMover: View {
    let what: FolderMove
    let done: (FolderChange) -> Void
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""
    @State private var naming = false
    @State private var problem: String?
    /// The folders as they were when a new one was made here, so that this page doesn’t change while it waits to close.
    @State private var before: FolderBook?

    /// The tabs can be places too. A chat can’t be put into another tab, so not when chats go along.
    private var offersTabs: Bool { what.chats.isEmpty && core.tabName(nil) != nil }

    /// Into `target`, or to the top: of `tab`, or of the tab it is in.
    private func move(_ target: ChatFolder?, to tab: LinkedApp?? = nil, made: Bool = false, failed: ((String) -> Void)? = nil) {
        guard let book = core.folderBook else { dismiss(); return }
        let moved = moved(book)
        guard let first = moved.first else { dismiss(); return }
        let from = book.folder(first.parent), siblings = book.inside(first.parent)
        let was = core.tab(of:first)
        let words = target.map { "Moved to “\($0.name)”" } ?? tab.map { "Moved to “\($0?.name ?? "Chats")”" }
            ?? "Moved out of “\(book.above(first).first?.name ?? "")”"
        let top = core.tabName((tab ?? was)?.id) ?? book.above(first).first?.tab
        var actions = moved.map { FolderBook.place($0.id,target?.id,tab:top) }
        var back = siblings.enumerated().filter { moved.contains($0.element) }.map {
            // Without a choice of the person before, it goes back to where it was seen; from a folder it needs none.
            FolderBook.place($0.element.id,first.parent,$0.offset,tab:$0.element.tab ?? (target == nil ? core.tabName(was?.id) : nil))
        }
        func chats(_ op: String, _ folder: ChatFolder, _ ids: Set<String>) -> JSON { ["op":op,"folder_id":folder.id,"chat_ids":ids.sorted()] }
        if let target {
            let added = what.chats.subtracting(target.ids)
            if !added.isEmpty { actions.append(chats("add",target,added)); if !made { back.append(chats("remove",target,added)) } }
        }
        if let from {
            let taken = what.chats.intersection(from.ids)
            if !taken.isEmpty { actions.append(chats("remove",from,taken)); back.append(chats("add",from,taken)) }
        }
        problem = nil
        core.updateFolders(book,actions:actions) { error in
            if let error { if let failed { failed(error) } else { problem = error }; return }
            done(FolderChange(words:words,back:back,made:made ? target?.name : nil))
            dismiss()
        }
    }

    private func moved(_ book: FolderBook) -> [ChatFolder] { book.folders.filter { one in what.folders.contains { $0.id == one.id } } }

    /// A new folder where they are now, and they into it. `failed` hears what went wrong, in place of this page.
    private func move(new name: String, photo: ProfilePhoto? = nil, failed: ((String?) -> Void)? = nil) {
        let said = { (words: String) in before = nil; if let failed { failed(words) } else { problem = words } }
        guard let book = core.folderBook, let now = moved(book).first, let title = ChatFolder.title(name) else { said("Folders changed. Reopen to review."); return }
        problem = nil; before = book
        core.updateFolders(book,actions:FolderBook.edits(nil,name:title,ids:[],parent:now.parent,tab:core.tabName(core.tab(of:now)?.id))) { error in
            if let error { said(error); return }
            guard let made = core.folderBook?.folders.first(where:{ $0.name == title }) else { said("Folders changed. Reopen to review."); return }
            /// As if nothing had been done, for another try with the same name and picture.
            func undo(_ words: String) {
                guard let book = core.folderBook, book.folder(made.id) != nil else { said(words); return }
                core.updateFolders(book,actions:[["op":"delete","folder_id":made.id]]) { _ in said(words) }
            }
            guard let photo else { move(made,made:true,failed:undo); return }
            core.setPicture(photo,of:["folder_id":made.id]) { good in
                // With its picture, the folders are newer than what is known here.
                core.refreshFolders {
                    if good { move(made,made:true,failed:undo) } else { undo("Couldn’t save the picture. Try again.") }
                }
            }
        }
    }

    var body: some View {
        NavigationStack {
            List {
                if let book = before ?? core.folderBook, let now = moved(book).first {
                    let closed = moved(book).reduce(into:Set([now.parent].compactMap { $0 })) { $0.formUnion(book.within($1.id)) }
                    let shown = book.folders.filter { !closed.contains($0.id) && PickMatch.matches(query,$0.name) }
                    let here = now.parent == nil ? core.tab(of:now)?.id ?? "chats" : nil
                    let toChats = offersTabs && here != "chats" && PickMatch.matches(query,"Chats")
                    let apps = offersTabs ? core.linkedApps.filter { $0.id != here && PickMatch.matches(query,$0.name) } : []
                    let typed = shown.isEmpty && !toChats && apps.isEmpty && !book.has(query) ? ChatFolder.title(query) : nil
                    Section {
                        if let problem { Text(problem).foregroundStyle(.red) }
                        Button {
                            if let typed { move(new:typed) } else { naming = true }
                        } label: {
                            if let typed { Label("New folder “\(typed)”",systemImage:"folder.badge.plus") }
                            else { Label("New folder",systemImage:"folder.badge.plus").shown() }
                        }
                        if offersTabs {
                            if toChats {
                                Button { move(nil,to:.some(nil)) } label: { Label("Chats",systemImage:"bubble.left.and.bubble.right").shown() }
                            }
                            ForEach(apps) { app in
                                Button { move(nil,to:.some(app)) } label: {
                                    HStack(spacing:12) {
                                        AppIcon(name:app.name,size:28,icon:app.icon)
                                        Text(verbatim:app.name).foregroundStyle(Color.primary)
                                            .alignmentGuide(.listRowSeparatorLeading) { $0[.leading] }
                                        Spacer()
                                    }.contentShape(Rectangle())
                                }
                            }
                        } else if query.isEmpty, let outermost = book.above(now).first {
                            Button { move(nil) } label: { Label("Out of “\(outermost.name)”",systemImage:"folder.badge.minus") }
                        }
                        ForEach(shown) { place in
                            Button { move(place) } label: {
                                HStack(spacing:12) {
                                    FolderIcon(folder:place,size:40,marked:true)
                                    VStack(alignment:.leading,spacing:2) {
                                        FolderTitle(place.name).foregroundStyle(Color.primary).lineLimit(2)
                                        if place.parent != nil {
                                            Text(verbatim:book.path(place)).font(.subheadline).foregroundStyle(Color.secondary).lineLimit(1).truncationMode(.head)
                                        }
                                    }
                                    Spacer()
                                }.contentShape(Rectangle())
                            }.accessibilityElement(children:.combine)
                        }
                    } header: {
                        let count = what.chats.count
                        Text(verbatim:(what.folders.count == 1 ? now.name : "\(what.folders.count) folders") + (count == 0 ? "" : count == 1 ? ", 1 chat" : ", \(count) chats")).textCase(nil)
                    }
                }
            }
            .disabled(core.editingFolders || before != nil)
            .searchable(text:$query,placement:.navigationBarDrawer(displayMode:.always),prompt:ScreenCover.own("Search folders"))
            .screen("Move to folder").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() }.disabled(core.editingFolders || before != nil) } }
            .coveredSheet(isPresented:$naming) { NewFolderHere { move(new:$0,photo:$1,failed:$2) } }
        }
        .onChange(of:core.folderAccount) { _,_ in dismiss() }
    }
}
