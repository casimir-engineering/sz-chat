import Foundation

typealias JSON = [String: Any]

extension Dictionary where Key == String, Value == Any {
    func text(_ key: String) -> String { self[key] as? String ?? "" }
    func object(_ key: String) -> JSON { self[key] as? JSON ?? [:] }
    func rows(_ key: String) -> [JSON] { self[key] as? [JSON] ?? [] }
    func flag(_ key: String) -> Bool { self[key] as? Bool ?? false }
    /// With these rows read once and for all. Otherwise every look at them reads them again.
    func withRows(_ key: String) -> JSON {
        guard self[key] != nil else { return self }
        var ready = self
        ready[key] = rows(key)
        return ready
    }
}

/// Namespace group IDs locally. Raw IDs cross the bridge only with group-specific intents.
enum GroupChat {
    /// Why nobody can write in a group for now.
    static func pause(_ code: String) -> String? {
        code == "group_needs_update" ? "Works again once everyone has updated SZ Chat." : reason(code)
    }

    /// Why a group couldn’t be created, joined or changed.
    static func reason(_ code: String) -> String? {
        switch code {
        case "group_needs_update": return "Someone in this group needs to update SZ Chat first."
        case "frame_too_large": return "That’s too many people for one invitation. Select fewer."
        default: return nil
        }
    }

    static func rawID(_ id: String) -> String? {
        guard id.hasPrefix("group:") else { return nil }
        let raw = id.dropFirst(6)
        guard raw.utf8.count == 32, raw.allSatisfy({ "0123456789abcdef".contains($0) }) else { return nil }
        return String(raw)
    }

    static let ownerNote = "Only you need to be friends with each invitee. New messages wait while you’re offline. Members see who wrote each message and get no earlier history."
    static let guestNote = "Only the creator needs to be your friend. New messages wait while the creator is offline. Members see each author’s identity. You won’t receive earlier history."
    static let directNote = "Choose 2 to 7 mutual friends. Everyone must accept before chatting. After setup you can chat directly without the creator online."

    static func valid(_ name: String, count: Int, direct: Bool) -> Bool {
        let title = name.trimmingCharacters(in:.whitespacesAndNewlines)
        return (1...80).contains(title.unicodeScalars.count) && count >= 2 && (!direct || count <= 7)
    }

    static func creation(_ name: String, ids: Set<String>, contacts: [JSON], token: String, direct: Bool = false) -> JSON? {
        let title = name.trimmingCharacters(in: .whitespacesAndNewlines)
        let friends = contacts.filter { ChatState.canForward($0, from: "") }.map { $0.text("conversation_id") }
        guard valid(title,count:ids.count,direct:direct), ids.isSubset(of:Set(friends)) else { return nil }
        var fields: JSON = ["title":title, "conversation_ids":ids.sorted(), "client_token":token]
        if !direct { fields["distribution"] = "owner" }
        return fields
    }

    // A later packet may reach the core while SwiftUI presents this page.
    // Acknowledge only through the last locally visible history record.
    static func readThrough(_ chat: JSON, id: String) -> String? {
        guard rawID(id) != nil, chat.text("conversation_id") == id,
              chat.text("group_state") != "invited", !chat.flag("has_later"),
              (chat["unread_count"] as? Int ?? 0) > 0,
              let history = chat.rows("items").last(where:{ $0.text("kind") != "event" })?.text("history_id"), !history.isEmpty else { return nil }
        return history
    }

    static func canHost(_ chat: JSON, id: String) -> Bool {
        guard rawID(id) != nil, chat.text("conversation_id") == id, chat.text("group_state") == "active",
              chat.text("group_notice").isEmpty else { return false }
        return chat.flag("is_creator")
    }

    static func audience(_ data: JSON) -> String {
        let total = data["member_count"] as? Int ?? data.rows("members").count
        if data.text("distribution") == "owner" {
            if data.flag("is_creator"), let joined = data["joined_count"] as? Int {
                return "\(joined.formatted()) of \(total.formatted()) joined"
            }
            return "\(max(0,total-1).formatted()) invited by " + data.text("creator_name")
        }
        return "\(total.formatted()) members"
    }

    private static func status(_ data: JSON) -> String {
        let distributed = data.text("distribution") == "owner"
        switch data.text("state") {
        case "invited": return "Group invitation"
        case "waiting":
            guard distributed else { return "Waiting for members" }
            return data.flag("is_creator") ? "Waiting for the first member" : "Awaiting creator confirmation"
        case "declined": return "Invitation declined"
        case "active": return audience(data)
        default: return "Group unavailable"
        }
    }

    private static func time(_ value: Any?, includeDate: Bool) -> String {
        guard let seconds = value as? NSNumber else { return "" }
        let date = Date(timeIntervalSince1970: seconds.doubleValue)
        if includeDate && !Calendar.current.isDateInToday(date) {
            return date.formatted(.dateTime.month(.abbreviated).day())
        }
        return date.formatted(date: .omitted, time: .shortened)
    }

    static func row(_ data: JSON) -> JSON? {
        let id = "group:" + data.text("group_id")
        guard rawID(id) != nil else { return nil }
        let active = data.text("state") == "active"
        let subtitle = data.text("notice").nonempty ?? pause(data.text("unavailable_reason"))
            ?? (active && !data.text("preview").isEmpty ? data.text("preview") : status(data))
        let updated = Int(((data["updated_at"] as? NSNumber)?.doubleValue ?? 0) * 1000)
        return ["conversation_id":id, "title":data.text("title"), "avatar":data.object("avatar"), "group_state":data.text("state"), "subtitle":subtitle, "group_summary":status(data), "newest_state":data.text("newest_state"),
                "muted":data.flag("muted"), "muted_until_ms":data["muted_until_ms"] ?? NSNull(), "muted_itself":data.flag("muted_itself"), "folder_muted":data.text("folder_muted"), "always_notify":data.flag("always_notify"),
                "mentioned":data.flag("mentioned"), "chat_deleted":data.flag("chat_deleted"), "features":data["features"] as? [String] ?? [],
                "unread":data.text("state") == "invited" || data.flag("unread"),
                "unread_count":max(0, data["unread_count"] as? Int ?? 0),
                "latest_history_id":data.text("latest_history_id"), "time_label":ChatTime.list(updated), "timestamp_ms":updated]
    }

    static func snapshot(_ data: JSON) -> JSON? {
        guard let row = row(data) else { return nil }
        let unavailable = data.text("notice").nonempty ?? pause(data.text("unavailable_reason"))
        let active = unavailable == nil && data.text("state") == "active" && data.flag("can_send")
        let creator = data["is_creator"] as? Bool ?? (data.text("distribution") != "owner"
            && data.rows("members").contains { $0.flag("self") && $0.flag("creator") })
        let header: JSON = ["title":data.text("title"), "subtitle":status(data)]
        let composer: JSON = ["visible":active, "enabled":active, "max_text_bytes":4096]
        let highlight = data.text("highlight_item_id")
        let items = data.rows("messages").map { message -> JSON in
            let outgoing = message.flag("outgoing")
            let state = message.text("state")
            let label: String
            switch state {
            case "accepted_by_owner": label = "Accepted by creator"
            case "queued", "delivered", "failed": label = state.capitalized
            default: label = ""
            }
            let sender = message.text("sender_conversation_id")
            let origin = sender.isEmpty ? message.text("sender") : sender
            let history = message.text("history_id")
            if message.text("kind") == "event" {
                return ["kind":"event", "item_id":history, "history_id":history, "text":message.text("text"),
                        "label":message.text("label")]
            }
            let itemID = history.isEmpty ? "\(origin.utf8.count):\(origin):" + message.text("message_id") : history
            let common: JSON = ["kind":"message", "item_id":itemID, "history_id":history, "text":message.text("text"),
                    "quote":message.object("quote"), "translation":message.object("translation"), "places":message.rows("places"),
                    "quote_translation":message.text("quote_translation"),
                    "highlighted":!history.isEmpty && history == highlight, "edited":message.flag("edited"),
                    "reactions":message.rows("reactions"), "actions":message.rows("actions"),
                    "time_label":time(message["sent_at"], includeDate:true), "sent_ms":Int(((message["sent_at"] as? NSNumber)?.doubleValue ?? 0) * 1000),
                    "status":["label":outgoing ? label : "", "state":outgoing ? state : ""],
                    "direction":outgoing ? "out" : "in", "group_sender":outgoing ? "" : message.text("sender"),
                    "sender_id":outgoing ? "" : sender]
            guard message.text("kind") == "transfer" else { return common }
            // A file has the same fields as one in any other chat.
            return message.merging(common) { _,known in known }
                .merging(["kind":"transfer", "status_label":message.text("transfer_label")]) { _,file in file }
        }
        return ["conversation_id":row.text("conversation_id"), "avatar":data.object("avatar"), "header":header, "items":items,
                "reactions_local":data.flag("reactions_local"), "reaction_choices":data["reaction_choices"] ?? NSNull(),
                "features":data["features"] as? [String] ?? [], "muted":data.flag("muted"), "muted_until_ms":data["muted_until_ms"] ?? NSNull(), "muted_itself":data.flag("muted_itself"), "folder_muted":data.text("folder_muted"), "always_notify":data.flag("always_notify"),
                "leave":data.object("leave"),
                "files_note":data.text("files_note"), "members_note":data.text("members_note"),
                "cannot_add":data["cannot_add"] as? [String] ?? [], "cannot_add_note":data.text("cannot_add_note"),
                "translate":data.object("translate"),
                "highlight_item_id":items.first(where: { $0.flag("highlighted") })?.text("item_id") ?? "",
                "has_earlier":data.flag("has_earlier"), "has_later":data.flag("has_later"),
                "unread_count":row["unread_count"] as? Int ?? 0,
                "group_state":data.text("state"), "group_notice":unavailable ?? "",
                "distribution":data.text("distribution"), "is_creator":creator,
                "creator_name":data.text("creator_name"), "audience_label":audience(data),
                "has_more_members":data.flag("has_more_members"), "members":data.rows("members"), "composer":composer]
    }
}

/// A stable, pre-folded directory keeps each selection independent of filtering work.
struct InviteDirectory {
    struct Friend: Identifiable {
        let id: String
        let row: JSON
        let searchable: String
    }
    let entries: [Friend]
    let ids: Set<String>

    init(_ rows: [JSON]) {
        var included = Set<String>()
        var friends = [Friend]()
        for row in rows where ChatState.canForward(row,from:"") {
            let id = row.text("conversation_id")
            guard included.insert(id).inserted else { continue }
            friends.append(Friend(id:id,row:row,searchable:PickMatch.fold(row.text("title"))))
        }
        entries = friends
        ids = included
    }

    func matching(_ query: String) -> [Friend] {
        entries.filter { PickMatch.matches(query,folded:$0.searchable) }
    }
}

/// Pages of members are bound to a group and exact requested offset.
struct GroupRoster {
    let group: String
    private(set) var people: [JSON]
    private(set) var more: Bool
    init(_ snapshot: JSON) {
        group = snapshot.text("conversation_id")
        people = snapshot.rows("members")
        more = snapshot.text("distribution") == "owner"
            && snapshot.flag("has_more_members") && !people.isEmpty
    }

    var request: JSON? {
        guard more, let id = GroupChat.rawID(group) else { return nil }
        return ["group_id":id,"offset":people.count]
    }

    mutating func append(_ reply: JSON, for current: String) -> Bool {
        guard more, current == group, reply["member_offset"] as? Int == people.count else { return false }
        let next = reply.rows("members")
        guard !next.isEmpty || !reply.flag("has_more_members") else { return false }
        people.append(contentsOf:next)
        more = reply.flag("has_more_members")
        return true
    }
}
