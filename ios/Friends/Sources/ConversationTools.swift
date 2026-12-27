import CryptoKit
import Foundation
import Security

/// Replies travel as ordinary Friends text so older clients can display them.
struct Draft: Codable, Equatable {
    var body = ""
    var quote = ""
    var token = UUID().uuidString
    /// The message that is quoted, where the chat can point to it.
    var quoteID: String?
    /// Set when feedback is quoted in a channel: who sent it, if they said so.
    var feedback: FeedbackSender?
    /// The people chosen from the list of members.
    var mentions: [Mentioned]?
    /// What the person wrote themselves, while the body is its translation.
    var own: OwnText?

    static func excerpt(_ text: String) -> String {
        String(text.replacingOccurrences(of: "\r\n", with: "\n")
            .replacingOccurrences(of: "\r", with: "\n")
            .trimmingCharacters(in: .whitespacesAndNewlines).prefix(240))
    }

    var outgoing: String {
        guard !quote.isEmpty else { return body }
        return quote.components(separatedBy: "\n").map { "> " + $0 }.joined(separator: "\n") + "\n\n" + body
    }

    static func parse(_ text: String) -> (quote: String, body: String) {
        guard text.hasPrefix("> "), let boundary = text.range(of: "\n\n") else { return ("", text) }
        let lines = text[..<boundary.lowerBound].components(separatedBy: "\n")
        let quote = lines.map { String($0.dropFirst(2)) }.joined(separator: "\n")
        guard lines.allSatisfy({ $0.hasPrefix("> ") }), !quote.isEmpty, quote.count <= 240,
              !text[boundary.upperBound...].isEmpty else { return ("", text) }
        return (quote, String(text[boundary.upperBound...]))
    }

    /// The words of a photo or file. They can be an answer alone; the empty line after it is gone then.
    static func caption(_ text: String) -> (quote: String, body: String) {
        let parsed = parse(text)
        guard parsed.quote.isEmpty else { return parsed }
        let lines = text.trimmingCharacters(in: .newlines).components(separatedBy: "\n")
        let quote = lines.map { String($0.dropFirst(2)) }.joined(separator: "\n")
        guard lines.allSatisfy({ $0.hasPrefix("> ") }), !quote.isEmpty, quote.count <= 240 else { return ("", text) }
        return (quote, "")
    }
}

/// A sent message that is being changed. It stays while the person is somewhere else, like a draft.
struct Editing: Codable, Equatable {
    let id: String
    var text: String
    var mentions: [Mentioned] = []
    /// What to ask before it goes out, for when the message itself isn’t loaded.
    var ask: [String: String] = [:]
}

struct ChatState: Codable, Equatable {
    var drafts: [String: Draft] = [:]
    /// By chat.
    var edits: [String: Editing]?
    var pinned: Set<String> = []
    var archived: Set<String> = []
    /// The pins from top to bottom. Also some that are gone, so that they come back to their place.
    var pinOrder: [String]?
    /// Marked as unread by hand.
    var unread: Set<String>?
    var assistantUndo: AssistantUndo?

    mutating func update(_ draft: Draft, in id: String) {
        if draft.body.isEmpty && draft.quote.isEmpty { drafts.removeValue(forKey: id) }
        else { drafts[id] = draft }
    }

    mutating func acknowledge(_ sent: Draft, in id: String) {
        guard let now = drafts[id] else { return }
        if now.token == sent.token { drafts.removeValue(forKey: id); return }
        // Typing went on while the message was being sent. Keep only what came after it.
        guard !sent.body.isEmpty || !sent.quote.isEmpty, now.body.hasPrefix(sent.body) else { return }
        let rest = now.body.dropFirst(sent.body.count).drop(while: \.isWhitespace)
        let answered = now.quote == sent.quote
        update(Draft(body: String(rest), quote: answered ? "" : now.quote, quoteID: answered ? nil : now.quoteID,
                     feedback: answered ? nil : now.feedback, mentions: now.mentions), in: id)
    }

    /// Adds changes made before this saved state could be opened.
    mutating func merge(_ fresh: ChatState) {
        drafts.merge(fresh.drafts) { _, new in new }
        if let more = fresh.edits { edits = (edits ?? [:]).merging(more) { _, new in new } }
        pinned = pinned.subtracting(fresh.archived).union(fresh.pinned)
        archived = archived.subtracting(fresh.pinned).union(fresh.archived)
        if let first = fresh.pinOrder { pinOrder = first + (pinOrder ?? []).filter { !first.contains($0) } }
        if let marked = fresh.unread { unread = (unread ?? []).union(marked) }
        assistantUndo = fresh.assistantUndo ?? assistantUndo
    }

    /// Drafts of linked chats were kept under a key of their own before these became ordinary chats.
    mutating func adoptLinkedDrafts() {
        for (key,draft) in drafts where key.hasPrefix("app:") {
            let parts = key.split(separator:":",maxSplits:2,omittingEmptySubsequences:false)
            guard parts.count == 3, let size = Int(parts[1]), parts[2].utf8.count > size + 1,
                  Array(parts[2].utf8)[size] == UInt8(ascii:":") else { continue }
            drafts.removeValue(forKey:key)
            let id = "app:" + parts[2]
            if drafts[id] == nil { drafts[id] = draft }
        }
    }

    mutating func forget(_ id: String) {
        drafts.removeValue(forKey: id)
        edits?.removeValue(forKey: id)
        pin(id,false)
        archived.remove(id)
        markUnread(id,false)
    }

    mutating func togglePin(_ id: String) { pin(id,!pinned.contains(id)) }

    mutating func toggleArchive(_ id: String) {
        pinned.remove(id)
        if !archived.insert(id).inserted { archived.remove(id) }
    }

    func ordered(_ ids: [String], archive: Bool) -> [String] {
        let rows = ids.filter { archived.contains($0) == archive }
        return arranged(rows.filter(pinned.contains)) + rows.filter { !pinned.contains($0) }
    }

    static func canForward(_ row: [String: Any], from source: String) -> Bool {
        // The Friends helper emits drop_label only for an accepted friend with no pending identity change.
        guard let id = row["conversation_id"] as? String, !id.isEmpty, id != source, id != "you", !LinkedChat.outside(id),
              row["blocked"] as? Bool == false, let allowed = row["drop_label"] as? String else { return false }
        return !allowed.isEmpty
    }
}

/// The key stays on this phone. Nothing is stored in preferences, in a synced folder or in plaintext on disk.
struct LocalVault {
    let url: URL
    let key: SymmetricKey
    let context: Data

    init(device: String, root: URL, key: SymmetricKey) {
        let context = Data(("SZ Chat chat state v1 " + device).utf8)
        self.context = context
        let name = SHA256.hash(data: context).map { String(format: "%02x", $0) }.joined()
        self.url = root.appendingPathComponent("chat-state-" + name)
        self.key = key
    }

    init(device: String) throws {
        let root = try FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask,
                                               appropriateFor: nil, create: false).appendingPathComponent("Friends")
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "app.shenzhen.messenger.local",
            kSecAttrAccount as String: "chat-state-v1",
            kSecAttrSynchronizable as String: false
        ]
        var lookup = query
        lookup[kSecReturnData as String] = true
        var result: CFTypeRef?
        let status = SecItemCopyMatching(lookup as CFDictionary, &result)
        switch status {
        case errSecSuccess:
            guard let bytes = result as? Data, bytes.count == 32 else { throw VaultError.locked }
            self.init(device: device, root: root, key: SymmetricKey(data: bytes))
        case errSecItemNotFound:
            let key = SymmetricKey(size: .bits256)
            var add = query
            add[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
            add[kSecValueData as String] = key.withUnsafeBytes { Data($0) }
            guard SecItemAdd(add as CFDictionary, nil) == errSecSuccess else { throw VaultError.locked }
            self.init(device: device, root: root, key: key)
        default: throw VaultError.locked
        }
    }

    enum VaultError: Error { case locked, missingBox }

    func read() throws -> ChatState {
        guard FileManager.default.fileExists(atPath: url.path) else { return ChatState() }
        let box = try AES.GCM.SealedBox(combined: Data(contentsOf: url))
        let bytes = try AES.GCM.open(box, using: key, authenticating: context)
        return try JSONDecoder().decode(ChatState.self, from: bytes)
    }

    func write(_ state: ChatState) throws {
        let bytes = try JSONEncoder().encode(state)
        guard let data = try AES.GCM.seal(bytes, using: key, authenticating: context).combined else {
            throw VaultError.missingBox
        }
        #if os(iOS)
        try data.write(to: url, options: [.atomic, .completeFileProtection])
        #else
        try data.write(to: url, options: .atomic)
        #endif
    }
}

struct ChatDestination: Hashable {
    var conversation = ""
    var message: String? = nil
    /// One of the person's own folders instead of a chat.
    var folder: String? = nil
    var archive = false
    /// The list of calls.
    var calls = false
    /// The page about it instead of the chat or the folder itself.
    var info = false
    /// Somebody in the contacts of a linked app, without a chat yet.
    var member = ""
    var name = ""
}

/// Local search results can overlap when a new message arrives between two
/// pages. Deduplicate by conversation and message, not by bare message ID.
struct HistorySearch {
    struct Hit: Identifiable {
        let id: ChatDestination
        let title: String
        let sender: String
        let time: String
        /// When it was sent, in milliseconds.
        let at: Int
        let excerpt: [JSON]
    }

    let conversation: String?
    let query: String
    private let paged: Bool
    private var consumed = 0
    private var seen = Set<ChatDestination>()
    private(set) var results = [Hit]()
    private(set) var pending: UUID?
    private(set) var more = false
    private(set) var problem: String?

    init(conversation: String?, query: String, paged: Bool) {
        self.conversation = conversation
        self.query = query.trimmingCharacters(in: .whitespacesAndNewlines)
        self.paged = paged
        if self.query.utf16.count > 200 { problem = "Try a shorter search." }
    }

    static func groupParams(group: String, message: String?) -> JSON {
        var params: JSON = ["group_id": group]
        if let message, !message.isEmpty { params["message_id"] = message }
        return params
    }

    mutating func begin() -> (UUID, JSON)? {
        guard pending == nil, !query.isEmpty, query.utf16.count <= 200, consumed == 0 || more else { return nil }
        var fields: JSON = ["query": query, "limit": 50]
        if let conversation {
            if let group = GroupChat.rawID(conversation) {
                guard paged else { return nil }
                fields["group_id"] = group
            } else {
                guard !conversation.isEmpty, !conversation.hasPrefix("group:") else { return nil }
                fields["conversation_id"] = conversation
            }
        } else if paged {
            fields["include_groups"] = true
        }
        if consumed > 0 { fields["offset"] = consumed }
        let token = UUID()
        pending = token
        problem = nil
        return (token, fields)
    }

    mutating func finish(_ token: UUID, reply: JSON?) {
        guard pending == token else { return }
        pending = nil
        guard let reply else {
            problem = "Couldn’t search this chat."
            return
        }
        let rows = reply.rows("results")
        for row in rows {
            let message = row.text("message_id")
            let chat = row.text("conversation_id")
            let group = GroupChat.rawID(chat)
            let target = ChatDestination(conversation: chat, message: message)
            guard !chat.isEmpty, conversation == nil || chat == conversation,
                  !chat.hasPrefix("group:") || (paged && group != nil),
                  row["group_id"] as? String == group, !message.isEmpty,
                  seen.insert(target).inserted else { continue }
            var excerpt = row.rows("excerpt")
            // Apps name what isn’t text in brackets before its name.
            if LinkedChat.isRef(chat), let start = excerpt.first?.text("text"),
               let mark = ["[File] ","[Photo] ","[Video] "].first(where:start.hasPrefix) {
                excerpt[0]["text"] = String(start.dropFirst(mark.count))
            }
            results.append(Hit(id: target, title: row.text("conversation_title"),
                               sender: row.text("sender_label"), time: row.text("time_label"),
                               at: (row["timestamp_ms"] as? NSNumber)?.intValue ?? 0, excerpt: excerpt))
        }
        let next = reply["next_offset"] as? Int ?? consumed + rows.count
        more = paged && reply.flag("more") && next > consumed
        consumed = next
    }
}
