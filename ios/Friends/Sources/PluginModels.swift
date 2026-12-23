import Foundation

/// App IDs are opaque and scoped to the current profile. The app and thread
/// always travel together, even when several apps use the same room IDs.
struct LinkedApp: Identifiable, Equatable {
    let id: String
    let peer: String
    let source: String
    let name: String
    let linked: Bool
    let unread: Int
    let count: Int

    init?(_ row: JSON) {
        id = row.text("app_id")
        peer = row.text("peer_id")
        source = row.text("source")
        name = row.text("name").isEmpty ? source : row.text("name")
        guard !id.isEmpty, !peer.isEmpty, !source.isEmpty, let enabled = row["linked"] as? Bool else { return nil }
        linked = enabled
        unread = max(0,row["unread"] as? Int ?? 0)
        count = max(0,row["thread_count"] as? Int ?? 0)
    }

    static func directory(_ reply: JSON) -> [LinkedApp]? {
        guard let rows = reply["apps"] as? [JSON] else { return nil }
        let apps = rows.compactMap(LinkedApp.init)
        guard apps.count == rows.count, Set(apps.map(\.id)).count == rows.count else { return nil }
        return apps
    }
}

struct AppRoom: Hashable {
    let app: String
    let thread: String
    var fields: JSON { ["app_id":app, "thread_id":thread] }
    var draftKey: String { "app:\(app.utf8.count):\(app):\(thread)" }

    func reply(to event: String, draft: Draft) -> JSON? {
        let text = draft.body.trimmingCharacters(in:.whitespacesAndNewlines)
        guard !event.isEmpty, !text.isEmpty, let uuid = UUID(uuidString:draft.token) else { return nil }
        var request = fields
        request["event_id"] = event
        request["text"] = text
        request["client_token"] = uuid.uuidString.lowercased().replacingOccurrences(of:"-",with:"")
        return request
    }
}

struct AppThread: Identifiable {
    let id: AppRoom
    let title: String
    let preview: String
    let unread: Int
    let time: String
    let matched: Bool

    init?(_ row: JSON, app: String) {
        let key = row.text("thread_id")
        guard !key.isEmpty, !app.isEmpty else { return nil }
        id = AppRoom(app:app,thread:key)
        title = row.text("title").isEmpty ? "Conversation" : row.text("title")
        preview = [row.text("sender"), row.text("text")].filter { !$0.isEmpty }.joined(separator:": ")
        unread = max(0,row["unread"] as? Int ?? 0)
        time = AppEvent.timestamp(row["timestamp_ms"] as? Int)
        matched = !row.text("match_id").isEmpty
    }
}

struct AppEvent: Identifiable {
    let id: Int
    let bubble: JSON

    static func timestamp(_ ms: Int?) -> String {
        guard let ms, ms > 0 else { return "" }
        let date = Date(timeIntervalSince1970:Double(ms)/1000)
        return date.formatted(date:Calendar.current.isDateInToday(date) ? .omitted : .abbreviated, time:.shortened)
    }

    init?(_ row: JSON) {
        guard let seq = row["seq"] as? Int, seq > 0, let outgoing = row["outgoing"] as? Bool else { return nil }
        id = seq
        let status: String
        switch row.text("status") {
        case "queued": status = "Queued"
        case "submitted": status = "Submitted to app"
        case "failed": status = "Failed"
        case "expired": status = "Reply expired"
        case "sent": status = "Sent"
        default: status = ""
        }
        bubble = ["kind":"message", "direction":outgoing ? "out":"in", "text":row.text("text"),
                  "group_sender":outgoing ? "" : row.text("sender"),
                  "time_label":Self.timestamp(row["timestamp_ms"] as? Int),
                  "status":["label":outgoing ? status : ""]]
    }
}

struct AppHistory {
    private(set) var messages: [AppEvent] = []
    private(set) var more = false
    private(set) var target = ""
    private(set) var filtered = false
    private(set) var loaded = false

    var readThrough: Int? { filtered ? nil : messages.last?.id }

    mutating func include(_ page: JSON, before: Int, searching: Bool, refresh: Bool = false) -> Bool {
        guard let rows = page["messages"] as? [JSON], let more = page["more"] as? Bool else { return false }
        let next = rows.compactMap(AppEvent.init)
        guard rows.count == next.count, (!next.isEmpty || !more),
              zip(next,next.dropFirst()).allSatisfy({ $0.id < $1.id }) else { return false }
        var hasMore = more
        if before == 0 {
            if refresh, !searching, !filtered, let first = next.first?.id, let start = messages.firstIndex(where:{ $0.id == first }), start > 0 {
                messages.replaceSubrange(start...,with:next)
                hasMore = self.more
            } else { messages = next }
            target = !searching && page.flag("can_reply") ? page.text("event_id") : ""
            filtered = searching
        } else {
            guard filtered == searching, messages.first?.id == before, (next.last?.id ?? 0) < before else { return false }
            messages.insert(contentsOf:next,at:0)
        }
        self.more = hasMore
        loaded = true
        return true
    }
}
