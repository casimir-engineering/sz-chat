import Foundation

extension Friends {
    /// The linked app in whose tab this folder is, with all that is in it. Nil: it is in Chats. Where the person put the
    /// outermost folder counts. If they never did, that is up to its chats: all
    /// of them come from one app that has a tab. Those that aren't here at the moment count too.
    func tab(of folder: ChatFolder) -> LinkedApp? {
        let outermost = folderBook?.above(folder).first ?? folder
        if let tab = outermost.tab { return linkedApps.first { $0.id == tab } }
        return tab(from:outermost.all)
    }

    /// Where it will be once these are the chats in it.
    func tab(of folder: ChatFolder, with ids: Set<String>) -> LinkedApp? {
        guard let book = folderBook else { return nil }
        let outermost = book.above(folder).first ?? folder
        if placesFolders && !outermost.all.isEmpty { return tab(of:outermost) }
        if let tab = outermost.tab { return linkedApps.first { $0.id == tab } }
        let within = book.within(outermost.id)
        return tab(from:book.folders.filter { $0.id != folder.id && within.contains($0.id) }.reduce(into:ids) { $0.formUnion($1.ids) })
    }

    /// Where a new folder with these chats will be.
    func tab(new ids: Set<String>, in parent: ChatFolder?) -> LinkedApp? {
        guard let parent else { return tab(from:ids) }
        return tab(of:parent,with:parent.ids.union(ids))
    }

    private func tab(from all: Set<String>) -> LinkedApp? {
        guard let first = all.first, let app = linkedApps.first(where:{ LinkedChat.inApp(first,$0.id) }) else { return nil }
        return all.allSatisfy { LinkedChat.inApp($0,app.id) } ? app : nil
    }

    /// These changes, and with them what keeps folders in their tab. One that the person never put into a tab is where its chats
    /// say, and without this a friend’s chat would take it out of the app’s tab. An empty one still goes by its first chats.
    /// `new`: made by the same plan a moment ago, so nobody has seen them anywhere yet.
    func staying(_ book: FolderBook, _ actions: [JSON], new: Set<String> = []) -> [JSON] {
        guard placesFolders, !linkedApps.isEmpty else { return actions }
        var now = Dictionary(uniqueKeysWithValues:book.folders.map { ($0.id,(parent:$0.parent,ids:$0.ids)) })
        var leaves = Set<String>(), placed = new
        func chats(_ top: String) -> Set<String> {
            var found = Set<String>(), next = [top], seen = Set<String>()
            while let id = next.popLast() {
                guard seen.insert(id).inserted, let one = now[id] else { continue }
                found.formUnion(one.ids)
                next += now.filter { $0.value.parent == id }.map(\.key)
            }
            return found
        }
        let before = Dictionary(uniqueKeysWithValues:book.inside(nil).map { ($0.id,chats($0.id)) })
        for (index,action) in actions.enumerated() {
            let id = action.text("folder_id"), ids = Set(action["chat_ids"] as? [String] ?? []), parent = action.text("parent_id").nonempty
            switch action.text("op") {
            case "create": now["new \(index)"] = (parent,ids)
            case "place": now[id]?.parent = parent; placed.insert(id)
            case "add": now[id]?.ids.formUnion(ids)
            case "remove": now[id]?.ids.subtract(ids)
            case "set": now[id]?.ids = ids
            case "delete":
                let inner = now.filter { $0.value.parent == id }.map(\.key), outer = now[id]?.parent
                // Those in it go where it is.
                if !inner.isEmpty && outer == nil { leaves.insert(id) }
                for one in inner { now[one]?.parent = outer }
                now[id] = nil
            default: break
            }
        }
        let stay = book.inside(nil).enumerated().compactMap { index,folder -> JSON? in
            guard folder.tab == nil, !folder.all.isEmpty, !placed.contains(folder.id) else { return nil }
            let here = tab(from:folder.all)?.id
            if now[folder.id] == nil { if !leaves.contains(folder.id) { return nil } }
            else if tab(from:folder.all.subtracting(before[folder.id] ?? []).union(chats(folder.id)))?.id == here { return nil }
            return FolderBook.place(folder.id,nil,index,tab:tabName(here))
        }
        // The library takes 512 at once.
        return stay.prefix(max(0,512 - actions.count)) + actions
    }

    /// The folders at the top of Chats, or of an app's tab.
    func topFolders(_ app: String?) -> [ChatFolder] { folderBook?.inside(nil).filter { tab(of:$0)?.id == app } ?? [] }

    /// What to call the tab of a folder that is made or moved: "chats" or the app. Nil where there is nothing to choose from.
    func tabName(_ app: String?) -> String? { placesFolders && !linkedApps.isEmpty ? app ?? "chats" : nil }

    /// The person’s own chats in the folders of an app’s tab. They show nowhere else, so what is new in them counts there, unless they are muted.
    func ownUnread(_ app: String) -> Int {
        guard placesFolders else { return 0 }
        let ids = topFolders(app).reduce(into:Set<String>()) { $0.formUnion($1.all) }.filter { !LinkedChat.isRef($0) }
        guard !ids.isEmpty else { return 0 }
        return (groupRows + chatRows).filter { ids.contains($0.text("conversation_id")) && !$0.flag("muted") && !local.archived.contains($0.text("conversation_id")) }
            .reduce(0) { $0 + max(0,$1["unread_count"] as? Int ?? 0) }
    }

    /// In which lists these chats show while they are in no folder of `app`’s tab, or of Chats.
    func lists(_ ids: Set<String>, _ app: LinkedApp?) -> String? {
        let own = ids.contains { !LinkedChat.isRef($0) }
        let its = app.map { app in ids.contains { LinkedChat.inApp($0,app.id) } } ?? false
        guard let app, its else { return own ? "in the main list" : nil }
        return own ? "in the main list or under “\(app.name)”" : "under “\(app.name)”"
    }
}
