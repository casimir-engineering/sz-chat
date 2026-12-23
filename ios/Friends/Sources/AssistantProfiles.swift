import Foundation

/// Resolve the live union at preview time. Renames keep their membership,
/// deleted folders grant nothing and new chats only enter via a live scope.
struct AssistantContext: Equatable {
    var selected = Set<String>()
    var folderIDs = Set<String>()
    var all = false
    var titles = false
    var excerpts = false
    var folders = false
    var history = false

    var set: Bool {
        !selected.isEmpty || !folderIDs.isEmpty || all || folders || history
    }
    var summary: String {
        var parts: [String] = []
        if all { parts.append("All chats") }
        else {
            if !selected.isEmpty { parts.append(selected.count == 1 ? "1 chat" : "\(selected.count) chats") }
            if !folderIDs.isEmpty { parts.append(folderIDs.count == 1 ? "1 folder" : "\(folderIDs.count) folders") }
        }
        if folders { parts.append("Folder names") }
        if history { parts.append("Recent turns") }
        return parts.joined(separator:" · ")
    }

    var accessDetails: String {
        var scope: [String] = []
        var shared: [String] = []
        if all {
            scope.append("All eligible chats, including future chats")
        } else {
            if !selected.isEmpty { scope.append(selected.count == 1 ? "1 chat" : "\(selected.count) chats") }
            if !folderIDs.isEmpty {
                scope.append((folderIDs.count == 1 ? "1 folder" : "\(folderIDs.count) folders") + ", including future chats")
            }
        }
        if !scope.isEmpty {
            shared.append(titles ? "Chat titles" : "Anonymous labels")
            if excerpts { shared.append("Latest previews") }
        }
        if folders { shared.append("All folder names and selected memberships") }
        return [scope.joined(separator:" and "), shared.joined(separator:" · ")].filter { !$0.isEmpty }.joined(separator:"\n")
    }

    func resolved(in book: FolderBook, choices: [ChatChoice]) -> Set<String> {
        let available = Set(choices.map(\.id))
        if all { return available }
        var result = selected
        for folder in book.folders where folderIDs.contains(folder.id) { result.formUnion(folder.ids) }
        return result.intersection(available)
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

extension ChatChoice {
    var canShare: Bool {
        isGroup ? row.text("group_state") == "active" : ChatState.canForward(row,from:"")
    }
}
