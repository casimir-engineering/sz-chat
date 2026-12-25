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
                                   tab: placed ? row.text("tab").nonempty : nil))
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
    /// What else belongs to it for the agent: the chats that went along, or what became of a suggestion.
    var more: String?
    private var message: JSON { ["role":outgoing ? "user" : "assistant", "content":[text,more ?? ""].filter { !$0.isEmpty }.joined(separator:"\n\n")] }

    /// As much of a conversation as fits, without its beginning.
    static func recent(_ turns: [AssistantTurn], bytes: Int) -> [JSON] {
        var left = bytes
        var found = [JSON]()
        for turn in turns.reversed() {
            let message = turn.message
            left -= message.text("content").utf8.count + 40
            guard left >= 0 else { break }
            found.append(message)
        }
        return found.reversed()
    }
}

/// A request is frozen when it is sent. Only the helper's alias-based body goes to HTTPS.
struct AssistantRequest: Identifiable {
    let id = UUID()
    let fields: JSON
    let titles: [String: String]
    let account: String
    let book: FolderBook
    let options: [AssistantControl]
    let prompt: String
    let model: String
    let includeFolders: Bool
    /// What was said before.
    let earlier: [AssistantTurn]
    /// Titles and messages of chats that go along, as the agent sees them.
    let shared: String

    let agent: AssistantProfile

    init?(prompt: String, agent: AssistantProfile, account: String, book: FolderBook, once: AssistantContext,
          choices: [ChatChoice], history: [AssistantTurn], options: [AssistantControl]) {
        let prompt = prompt.trimmingCharacters(in:.whitespacesAndNewlines)
        let model = agent.model
        let choices = choices.filter(\.canShare)
        let permanent = agent.scope.resolved(in:book,choices:choices)
        let temporary = once.resolved(in:book,choices:choices)
        let selected = permanent.union(temporary)
        let includeFolders = once.folders || agent.scope.folders
        guard !account.isEmpty, (1...8000).contains(prompt.unicodeScalars.count),
              (1...128).contains(model.utf8.count), selected.count <= 2000,
              once.all || once.selected.isSubset(of:temporary) else { return nil }
        self.agent = agent
        var chats: [JSON] = []
        var titles: [String: String] = [:]
        for chat in choices where selected.contains(chat.id) {
            let includeTitles = (permanent.contains(chat.id) && agent.scope.titles) ||
                (temporary.contains(chat.id) && once.titles)
            let includeExcerpts = (permanent.contains(chat.id) && agent.scope.excerpts) ||
                (temporary.contains(chat.id) && once.excerpts)
            var fields: JSON = ["id":chat.id, "title":includeTitles ? String(chat.title.unicodeScalars.prefix(256)) : ""]
            if includeExcerpts {
                let excerpt = chat.row.text("subtitle")
                if !excerpt.isEmpty { fields["excerpt"] = String(excerpt.unicodeScalars.prefix(2000)) }
            }
            titles[chat.id] = chat.title
            chats.append(fields)
        }
        guard Set(titles.keys) == selected, titles.count == chats.count else { return nil }
        self.fields = ["agent_id":agent.id, "agent_version":agent.version, "once":once.grant,
                       "revision":book.revision, "prompt":prompt, "model":model,
                       "history":[], "chats":chats, "share_folders":includeFolders,
                       "controls":options.map { ["id":$0.rawValue, "description":$0.description] }]
        earlier = history
        shared = chats.filter { !$0.text("title").isEmpty }.map { row in
            "- " + row.text("title") + (row.text("excerpt").isEmpty ? "" : ": " + row.text("excerpt"))
        }.joined(separator:"\n")
        self.model = model
        self.titles = titles
        self.account = account
        self.book = book
        self.options = options
        self.prompt = prompt
        self.includeFolders = includeFolders
    }

    func current(account: String, book: FolderBook?, choices: [ChatChoice]) -> Bool {
        guard self.account == account, self.book == book else { return false }
        let selected = choices.filter { $0.canShare && titles[$0.id] != nil }
        return selected.count == titles.count && selected.allSatisfy { titles[$0.id] == $0.title }
    }

    func reviewFolder(_ action: JSON) -> String? {
        if action.text("op") == "setting" {
            let label = action.text("label")
            return label.isEmpty ? nil : label
        }
        guard let ids = action["chat_ids"] as? [String] ?? (action["chat_ids"] == nil ? [] : nil),
              ids.allSatisfy({ titles[$0] != nil }) else { return nil }
        let names = ids.compactMap { titles[$0] }.map { "“\($0)”" }.joined(separator: ", ")
        let name = ChatFolder.title(action.text("name"))
        let op = action.text("op")
        if op == "create", let name {
            return "Create “\(name)”" + (names.isEmpty ? "" : " with \(names)")
        }
        guard includeFolders, let old = book.folder(action.text("folder_id"))?.name else { return nil }
        switch op {
        case "rename": return name.map { "Rename “\(old)” to “\($0)”" }
        case "add" where !names.isEmpty: return "Add \(names) to “\(old)”"
        case "remove" where !names.isEmpty: return "Remove \(names) from “\(old)”"
        case "delete": return "Delete folder “\(old)”. Keep all chats."
        default: return nil
        }
    }
}

enum AssistantControl: String, CaseIterable, Codable {
    case settings, appearance, updates, notifications, profile, devices, relay, folders
    case newGroup = "new_group", addFriend = "add_friend", search, chat, call
    case pin, unpin, archive, unarchive, draft, theme, sounds, ringing, textPriority = "text_priority"

    var description: String {
        switch self {
        case .settings: return "Open Settings"
        case .appearance: return "Open Appearance settings"
        case .updates: return "Open App updates"
        case .notifications: return "Open notification settings"
        case .profile: return "Open profile to edit name, photo or QR code"
        case .devices: return "Open linked devices"
        case .relay: return "Open Bluetooth relay settings"
        case .folders: return "Manage chat folders"
        case .newGroup: return "Open new group setup"
        case .addFriend: return "Open Add Friends and Nearby"
        case .search: return "Search messages on this device. Use value as query."
        case .chat: return "Open one selected chat or group"
        case .call: return "Open one selected chat for calling. The user starts the call."
        case .pin: return "Pin selected chats and remove them from the archive"
        case .unpin: return "Unpin selected chats"
        case .archive: return "Archive selected chats and unpin them"
        case .unarchive: return "Unarchive selected chats"
        case .draft: return "Save value as a draft in one selected chat. Only the user can send it."
        case .theme: return "Set theme. Use day, night, system or sunset."
        case .sounds: return "Set message sounds. Use on or off."
        case .ringing: return "Set ringing while locked. Use on or off."
        case .textPriority: return "Set screen sharing text priority. Use on or off."
        }
    }

    var preference: String? {
        switch self {
        case .theme: return "appearance"
        case .sounds: return "messageSounds"
        case .ringing: return "backgroundCallRinging"
        case .textPriority: return "screenTextPriority"
        default: return nil
        }
    }
}

struct AssistantInstruction: Identifiable {
    let id = UUID()
    let control: AssistantControl
    let ids: [String]
    let value: String
    let review: String
    let opens: Bool

    init?(_ command: JSON, request: AssistantRequest) {
        guard let action = AssistantControl(rawValue:command.text("id")), request.options.contains(action),
              let ids = command["chat_ids"] as? [String], let value = command["value"] as? String,
              value.unicodeScalars.count <= 4000, Set(ids).count == ids.count,
              ids.allSatisfy({ request.titles[$0] != nil }) else { return nil }
        let names = ids.compactMap { request.titles[$0] }.map { "“\($0)”" }.joined(separator:", ")
        var opens = false
        let review: String
        switch action {
        case .chat, .call:
            guard ids.count == 1, value.isEmpty else { return nil }
            review = action == .chat ? "Open \(names)" : "Open \(names). Tap the phone to call."
            opens = true
        case .search:
            guard ids.isEmpty, !value.isEmpty else { return nil }
            review = "Search messages for “\(value)”"
            opens = true
        case .draft:
            guard ids.count == 1, !value.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty,
                  value.utf8.count <= 4096 else { return nil }
            review = "Replace the draft in \(names) with\n\(value)"
        case .pin, .unpin, .archive, .unarchive:
            guard !ids.isEmpty, value.isEmpty else { return nil }
            let verb: String
            switch action {
            case .pin: verb = "Pin and unarchive"
            case .archive: verb = "Archive and unpin"
            case .unpin: verb = "Unpin"
            default: verb = "Unarchive"
            }
            review = "\(verb) \(names)"
        case .theme:
            guard ids.isEmpty, Appearance.allCases.contains(where: { $0.rawValue.lowercased() == value }) else { return nil }
            review = "Set appearance to \(value.capitalized)"
        case .sounds, .ringing, .textPriority:
            guard ids.isEmpty, ["on","off"].contains(value) else { return nil }
            let key = action == .sounds ? "Message sounds" : action == .ringing ? "Ring while locked" : "Text priority"
            review = "\(key) · \(value.capitalized)"
        default:
            guard ids.isEmpty, value.isEmpty else { return nil }
            review = action.description
            opens = true
        }
        self.control = action
        self.value = value
        self.ids = ids
        self.review = review
        self.opens = opens
    }
}

struct AssistantPlan: Identifiable {
    let id = UUID()
    let request: AssistantRequest
    let ticket: String
    let reply: String
    let actions: [JSON]
    let instructions: [AssistantInstruction]
    let review: [String]
    var deletes: Bool { actions.contains { $0.text("op") == "delete" } }

    init?(_ result: JSON, request: AssistantRequest, ticket: String) {
        guard !ticket.isEmpty, result.text("ticket") == ticket else { return nil }
        self.ticket = ticket
        guard let actions = result["actions"] as? [JSON], let commands = result["controls"] as? [JSON] else { return nil }
        let local = commands.compactMap { AssistantInstruction($0, request:request) }
        let changes = actions.compactMap(request.reviewFolder)
        guard commands.count <= 32, local.count == commands.count, changes.count == actions.count else { return nil }
        self.request = request
        reply = result.text("reply")
        self.actions = actions
        self.instructions = local
        self.review = changes + local.map(\.review)
    }
}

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
        guard AssistantControl.allCases.contains(where: { $0.preference == key }) else { return }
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

    mutating func applyAssistant(_ instructions: [AssistantInstruction], defaults: UserDefaults = .standard) {
        var undo = assistantUndo ?? AssistantUndo()
        for instruction in instructions where !instruction.opens {
            if let key = instruction.control.preference {
                let next = instruction.control == .theme ? instruction.value.capitalized : instruction.value
                undo.preferences[key] = AssistantUndo.change(undo.preferences[key], AssistantUndo.read(key, defaults), next)
                AssistantUndo.write(key, next, defaults)
                continue
            }
            for id in instruction.ids {
                let current = position(id)
                let next: AssistantUndo.Position
                switch instruction.control {
                case .pin: next = .pinned
                case .archive: next = .archived
                case .unpin where current == .pinned, .unarchive where current == .archived: next = .normal
                case .draft:
                    let draft = Draft(body: instruction.value)
                    undo.drafts[id] = AssistantUndo.change(undo.drafts[id], drafts[id], draft)
                    drafts[id] = draft
                    continue
                default: continue
                }
                undo.positions[id] = AssistantUndo.change(undo.positions[id], current, next)
                position(id, next)
            }
        }
        assistantUndo = undo.empty ? nil : undo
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
