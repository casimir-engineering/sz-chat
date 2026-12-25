import Foundation

extension Friends {
    /// The linked app in whose tab this folder is, with all that is in it. Nil: it is in Chats. That is up to its chats: all
    /// of them come from one app that has a tab. Those that aren't here at the moment count too.
    func tab(of folder: ChatFolder) -> LinkedApp? {
        guard let all = folderBook.map({ ($0.above(folder).first ?? folder).all }), let first = all.first,
              let app = linkedApps.first(where:{ LinkedChat.inApp(first,$0.id) }) else { return nil }
        return all.allSatisfy { LinkedChat.inApp($0,app.id) } ? app : nil
    }

    /// The folders at the top of Chats, or of an app's tab.
    func topFolders(_ app: String?) -> [ChatFolder] { folderBook?.inside(nil).filter { tab(of:$0)?.id == app } ?? [] }
}
