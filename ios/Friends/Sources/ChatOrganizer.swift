import Foundation

struct ChatFolder: Identifiable, Equatable {
    let id: String
    let name: String
    /// The chats directly in it.
    let ids: Set<String>
    var picture = ""
    /// The folder it is in.
    var parent: String?
    /// Its chats, and those of all folders in it.
    let all: Set<String>
    /// Where the person put it: "chats" or the ID of a linked app. Nil: they never said, or it is in another folder.
    var tab: String?
    /// Muted itself, and until when if that ends.
    var muted = false
    var mutedUntil: Date?
    /// The outermost muted folder around it.
    var mutedIn: String?
    var quiet: Bool { muted || mutedIn != nil }

    static func title(_ input: String) -> String? {
        let trimmed = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard (1...80).contains(trimmed.unicodeScalars.count),
              trimmed.rangeOfCharacter(from: .controlCharacters) == nil else { return nil }
        return trimmed
    }
}

struct FolderBook: Equatable {
    let revision: Int
    let folders: [ChatFolder]
    let canUndo: Bool
    /// A folder can be in another one.
    let nested: Bool
    /// It can be put into the tab of an app.
    let placed: Bool

    init?(_ data: JSON, nested: Bool, placed: Bool = false) {
        guard let revision = data["revision"] as? Int, revision >= 0, let rows = data["folders"] as? [JSON],
              let undo = data["can_undo"] as? Bool else { return nil }
        var seen = Set<String>()
        var list: [ChatFolder] = []
        for row in rows {
            let id = row.text("id")
            guard !id.isEmpty, seen.insert(id).inserted, !row.text("name").isEmpty,
                  let chats = row["chat_ids"] as? [String] else { return nil }
            list.append(ChatFolder(id: id, name: row.text("name"), ids: Set(chats),
                                   picture: row.object("avatar").text("kind") == "image" ? row.object("avatar").text("path") : "",
                                   parent: nested ? row.text("parent_id").nonempty : nil,
                                   all: Set(nested ? row["all_chat_ids"] as? [String] ?? chats : chats),
                                   tab: placed ? row.text("tab").nonempty : nil,
                                   muted: row.flag("muted"),
                                   mutedUntil: (row["muted_until_ms"] as? NSNumber).flatMap { $0.doubleValue > 0 ? Date(timeIntervalSince1970: $0.doubleValue / 1000) : nil },
                                   mutedIn: row.text("muted_in").nonempty))
        }
        self.revision = revision
        folders = list
        canUndo = undo
        self.nested = nested
        self.placed = placed
    }

    func folder(_ id: String?) -> ChatFolder? { folders.first { $0.id == id } }
    /// Whether another folder than `own` has this name.
    func has(_ name: String, own: String? = nil) -> Bool {
        guard let cleaned = ChatFolder.title(name) else { return false }
        return folders.contains { $0.id != own && $0.name.lowercased() == cleaned.lowercased() }
    }

    static func edits(_ original: ChatFolder?, name: String, ids: Set<String>, parent: String? = nil, tab: String? = nil) -> [JSON] {
        guard let title = ChatFolder.title(name) else { return [] }
        guard let original else {
            var action: JSON = ["op":"create", "name":title, "chat_ids":ids.sorted()]
            if let parent { action["parent_id"] = parent } else if let tab { action["tab"] = tab }
            return [action]
        }
        var actions: [JSON] = []
        if original.name != title { actions.append(["op":"rename", "folder_id":original.id, "name":title]) }
        if original.ids.union(ids).contains(where:LinkedChat.outside) {
            // Chats of an app that isn't linked now stay in the folder, so send only what changed.
            let added = ids.subtracting(original.ids), removed = original.ids.subtracting(ids)
            if !added.isEmpty { actions.append(["op":"add", "folder_id":original.id, "chat_ids":added.sorted()]) }
            if !removed.isEmpty { actions.append(["op":"remove", "folder_id":original.id, "chat_ids":removed.sorted()]) }
        } else if original.ids != ids {
            actions.append(["op":"set", "folder_id":original.id, "chat_ids":ids.sorted()])
        }
        return actions
    }
}

struct ChatChoice: Identifiable {
    let id: String
    let title: String
    let row: JSON

    static func available(_ rows: [JSON]) -> [ChatChoice] {
        var seen = Set<String>()
        return rows.compactMap { row in
            let id = row.text("conversation_id")
            guard id != "you", !id.isEmpty, !id.hasPrefix("request:"), !row.flag("blocked"), seen.insert(id).inserted else { return nil }
            let title = row.text("title")
            return ChatChoice(id: id, title: title.isEmpty ? "Untitled chat" : title, row: row)
        }
    }

    func matches(_ query: String) -> Bool {
        PickMatch.matches(query,title,row.object("app").text("name"))
    }

    var isGroup: Bool { GroupChat.rawID(id) != nil }
}

struct AssistantTurn: Identifiable, Codable {
    var id = UUID()
    let outgoing: Bool
    let text: String
    var time = Date()
    /// What else belongs to it for the agent, such as the chats that went along.
    var more: String?
    /// What the agent said itself, with its references in place of names.
    var told: String?
    /// How many pictures went with it. They aren't saved.
    var pictures: Int?
    /// An answer from while the agent couldn't read chats.
    var apart: Bool?
    private func message(_ seen: [Data]) -> JSON {
        var parts = [told ?? text,more ?? ""]
        if let pictures, seen.isEmpty { parts.append("(\(AssistantPictures.count(pictures)) sent with this message can’t be seen any more.)") }
        let words = parts.filter { !$0.isEmpty }.joined(separator:"\n\n")
        return ["role":outgoing ? "user" : "assistant","content":seen.isEmpty ? words : AssistantPictures.content(words,seen)]
    }
    /// A picture counts about as much as the model reads for it.
    var size: Int { message([]).text("content").utf8.count + 40 + (pictures ?? 0) * 6000 }

    /// The newest of a conversation that fit, starting with a question.
    /// `sent`: the pictures that go along again.
    static func recent(_ turns: [AssistantTurn], bytes: Int, sent: [UUID: [Data]] = [:]) -> [JSON] {
        var left = bytes
        let fit = turns.reversed().prefix { left -= $0.size; return left >= 0 }.reversed()
        return fit.drop { !$0.outgoing }.map { $0.message(sent[$0.id] ?? []) }
    }
}

/// What agents changed before each change got an Undo of its own.
/// Track only assistant-edited values. A later manual change wins during undo.
struct AssistantUndo: Codable, Equatable {
    struct Change<T: Codable & Equatable>: Codable, Equatable {
        let before: T
        let after: T
    }
    enum Position: String, Codable { case normal, pinned, archived }
    var positions: [String: Change<Position>] = [:]
    var drafts: [String: Change<Draft?>] = [:]
    var preferences: [String: Change<String>] = [:]
    var empty: Bool { positions.isEmpty && drafts.isEmpty && preferences.isEmpty }

    static func change<T>(_ prior: Change<T>?, _ current: T, _ next: T) -> Change<T>? {
        let initial = prior.flatMap { $0.after == current ? $0 : nil }?.before ?? current
        return initial == next ? nil : Change(before: initial, after: next)
    }

    static func read(_ key: String, _ defaults: UserDefaults) -> String {
        if key == "appearance" { return defaults.string(forKey:key) ?? Appearance.system.rawValue }
        return defaults.object(forKey:key) == nil || defaults.bool(forKey:key) ? "on" : "off"
    }
    static func write(_ key: String, _ value: String, _ defaults: UserDefaults) {
        guard ["appearance","messageSounds","backgroundCallRinging","screenTextPriority"].contains(key) else { return }
        if key == "appearance" { defaults.set(value, forKey:key) }
        else { defaults.set(value == "on", forKey:key) }
    }
}

extension ChatState {
    private func position(_ id: String) -> AssistantUndo.Position {
        pinned.contains(id) ? .pinned : archived.contains(id) ? .archived : .normal
    }
    private mutating func position(_ id: String, _ next: AssistantUndo.Position) {
        pinned.remove(id)
        archived.remove(id)
        if next == .pinned { pinned.insert(id) }
        if next == .archived { archived.insert(id) }
    }

    mutating func undoAssistant(defaults: UserDefaults = .standard) {
        guard let undo = assistantUndo else { return }
        for (id, value) in undo.positions where position(id) == value.after { position(id, value.before) }
        for (id, value) in undo.drafts where drafts[id] == value.after { drafts[id] = value.before }
        for (key, value) in undo.preferences where AssistantUndo.read(key, defaults) == value.after {
            AssistantUndo.write(key, value.before, defaults)
        }
        assistantUndo = nil
    }
}
