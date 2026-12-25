import Foundation

/// Resolve the live union when a message is sent. Renames keep their membership,
/// deleted folders grant nothing and new chats only enter via a live scope.
struct AssistantContext: Equatable {
    var selected = Set<String>()
    var folderIDs = Set<String>()
    var all = false
    var titles = false
    var excerpts = false
    var folders = false

    var coversChats: Bool { all || !selected.isEmpty || !folderIDs.isEmpty }

    var summary: String {
        if all { return "all chats" }
        var parts = [String]()
        if !selected.isEmpty { parts.append(selected.count == 1 ? "1 chat" : "\(selected.count) chats") }
        if !folderIDs.isEmpty { parts.append(folderIDs.count == 1 ? "the chats in 1 folder" : "the chats in \(folderIDs.count) folders") }
        return parts.isEmpty ? "none of your chats" : parts.joined(separator:" and ")
    }

    /// What is left of this access for one message next to the lasting one.
    func beyond(_ lasting: AssistantContext) -> AssistantContext {
        guard !lasting.all, lasting.coversChats else { return AssistantContext() }
        var left = self
        left.selected.subtract(lasting.selected)
        left.folderIDs.subtract(lasting.folderIDs)
        return left.coversChats ? left : AssistantContext()
    }

    func includes(_ chat: String, _ folders: [ChatFolder]) -> Bool {
        all || selected.contains(chat) || folders.contains { folderIDs.contains($0.id) && $0.ids.contains(chat) }
    }
}

extension AssistantContext {
    var grant: JSON {
        ["chat_ids":all ? [] : selected.sorted(), "folder_ids":all ? [] : folderIDs.sorted(),
         "all":all, "titles":titles, "excerpts":excerpts, "share_folders":folders]
    }

    static func read(_ data: JSON) -> AssistantContext? {
        guard let chats = data["chat_ids"] as? [String], let groups = data["folder_ids"] as? [String],
              let all = data["all"] as? Bool, let titles = data["titles"] as? Bool,
              let excerpts = data["excerpts"] as? Bool, let names = data["share_folders"] as? Bool else { return nil }
        return AssistantContext(selected:Set(chats),folderIDs:Set(groups),all:all,titles:titles,excerpts:excerpts,folders:names)
    }
}

struct AssistantProfile: Equatable, Identifiable {
    let id: String
    let version: Int
    let name: String
    let model: String
    let scope: AssistantContext

    init?(_ row: JSON) {
        guard !row.text("id").isEmpty, let version = row["version"] as? Int,
              !row.text("name").isEmpty, !row.text("model").isEmpty,
              let scope = AssistantContext.read(row.object("grant")) else { return nil }
        id = row.text("id")
        self.version = version
        name = row.text("name")
        model = row.text("model")
        self.scope = scope
    }

    var reference: JSON { ["agent_id":id, "agent_version":version] }
}
