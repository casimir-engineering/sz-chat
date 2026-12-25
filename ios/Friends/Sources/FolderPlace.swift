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
