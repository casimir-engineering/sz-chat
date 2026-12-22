import Foundation

struct NearbyEntry: Identifiable {
    enum Kind: String { case incoming, outgoing, friend, visible }
    let row: JSON
    let kind: Kind
    var conversation: String { row.text("conversation_id") }
    var nearby: String { row.text("nearby_id") }
    var id: String { conversation.isEmpty ? "n/" + nearby : "c/" + conversation }
    var canRequest: Bool {
        kind == .visible && !nearby.isEmpty && Self.offers(row.object("action"), intent: "send_request")
    }

    static func offers(_ action: JSON, intent: String) -> Bool {
        action.text("action") == intent && !action.flag("disabled") &&
            action.object("arm").isEmpty && action.object("confirm").isEmpty
    }

    func allows(_ intent: String) -> Bool {
        switch intent {
        case "send_request": return canRequest
        case "cancel_request": return kind == .outgoing && !conversation.isEmpty && row.text("drop_label").isEmpty
        case "accept_request", "decline_request":
            return kind == .incoming && !conversation.isEmpty &&
                row.rows("actions").contains { Self.offers($0, intent: intent) }
        default: return false
        }
    }
}

/// Only the helper knows the relationship. Never join strangers by display name, avatar, or a translated label.
struct NearbyDirectory {
    private(set) var pending: [NearbyEntry] = []
    private(set) var accepted: [NearbyEntry] = []
    private var excluded: Set<String> = []

    mutating func update(_ rows: [JSON]) {
        let tracked = Set((pending + accepted).map(\.conversation))
        pending.removeAll(keepingCapacity:true)
        accepted.removeAll(keepingCapacity:true)
        excluded.removeAll(keepingCapacity:true)
        var incoming: [NearbyEntry] = [], outgoing: [NearbyEntry] = []
        for row in rows {
            let id = row.text("conversation_id")
            guard !id.isEmpty, id != "you", !excluded.contains(id) else { continue }
            if row.flag("blocked") {
                excluded.insert(id)
                continue
            }
            switch row.text("request_direction") {
            case "outgoing": outgoing.append(NearbyEntry(row:row, kind:.outgoing))
            case "incoming": incoming.append(NearbyEntry(row:row, kind:.incoming))
            default:
                if row.object("waiting").text("kind") == "request" {
                    incoming.append(NearbyEntry(row:row, kind:.incoming))
                } else if tracked.contains(id) && !row.text("drop_label").isEmpty &&
                            row.object("waiting").text("kind") != "key_change" {
                    accepted.append(NearbyEntry(row:row, kind:.friend))
                } else { continue }
            }
            excluded.insert(id)
        }
        pending = incoming + outgoing
    }

    func people(_ rows: [JSON]) -> [NearbyEntry] {
        var seen = Set<String>()
        return rows.compactMap { row in
            let conversation = row.text("conversation_id")
            guard !row.flag("blocked"), !excluded.contains(conversation),
                  !conversation.isEmpty || !row.text("nearby_id").isEmpty else { return nil }
            let person = NearbyEntry(row: row, kind: conversation.isEmpty ? .visible : .friend)
            guard person.kind == .friend || person.canRequest else { return nil }
            return seen.insert(person.id).inserted ? person : nil
        }
    }
}
