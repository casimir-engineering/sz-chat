import SwiftUI

@main
struct ChatKeyboardFixtureApp: App {
    @StateObject private var core = Friends.shared

    var body: some Scene {
        WindowGroup {
            NavigationStack { Chat(id: ChatKeyboardFixture.conversation) }
                .environmentObject(core)
                .modifier(AppearanceModifier())
        }
    }
}

enum ChatKeyboardFixture {
    private static let rawGroup = String(repeating: "a1", count: 16)
    private static let group = "group:" + rawGroup
    static let conversation = ProcessInfo.processInfo.arguments.contains("-group-history") ? group : "keyboard-fixture"
    private static let subscription = "keyboard-fixture-subscription"
    private static let history: [JSON] = (1...120).map { index in
        message(id: "fixture-\(index)", text: "Earlier message \(index)", outgoing: index.isMultiple(of: 2))
    }

    static func submit(_ request: JSON, to core: Friends) {
        let id = request.text("id")
        switch request.text("type") {
        case "subscribe" where request.text("view") == "group_conversation":
            if ProcessInfo.processInfo.arguments.contains("-group-routes") {
                core.settings = ["mesh":["debug":true]]
            }
            let params = request.object("params")
            guard params.text("group_id") == rawGroup else { return }
            let anchor = params.text("message_id")
            guard anchor.isEmpty || anchor == "history-23" else { return }
            let range = anchor.isEmpty ? 501...560 : 1...60
            let messages: [JSON] = range.map { index in
                ["message_id": "wire-\(index)", "history_id": "history-\(index)", "sender":"Ari",
                 "text": index == 23 ? "Observatory meeting" : "Group message \(index)",
                 "outgoing":index.isMultiple(of:2)]
            }
            core.receive(["type":"snapshot", "view":"group_conversation", "subscription":subscription,
                          "data":["group_id":rawGroup, "title":"Night sky", "state":"active", "member_count":3,
                                  "messages":messages, "highlight_item_id":anchor, "can_send":true,
                                  "has_later":!anchor.isEmpty, "has_earlier":anchor.isEmpty]])
            reply(id, result:["subscription":subscription], to: core)
        case "message_info" where request.text("group_id") == rawGroup:
            let message = request.text("message_id")
            if message == "history-557" || message == "history-559" {
                let nodes: [JSON] = [
                    ["name":"Ada", "info":"Author", "address":String(repeating:"01ab", count:16)],
                    ["name":"Bo", "info":"TCP · 127.0.0.1:4444", "address":String(repeating:"9f6d",count:16)],
                    ["name":"You", "address":String(repeating:"cc10",count:16)]
                ]
                var facts: JSON = ["route":"lan", "prior_route":"unknown", "nodes":nodes]
                if message == "history-559" {
                    facts["prior_route"] = "bluetooth"
                    facts["hops"] = 2
                }
                reply(id, result:facts, to:core)
                return
            }
            guard message == "history-23" else { return }
            reply(id, result:["route":"bluetooth", "hops":3, "nodes":[["name":"Hidden node"]]], to:core)
        case "search_messages" where request.text("group_id") == rawGroup:
            let hit: JSON = ["group_id":rawGroup, "conversation_id":group, "message_id":"history-23",
                             "sender_label":"Ari", "time_label":"Jun 8",
                             "excerpt":[["text":"Observatory","match":true], ["text":" meeting"]]]
            let found = request.text("query").lowercased() == "observatory"
            reply(id, result:["results":found ? [hit] : [], "more":false], to: core)
        case "open_conversation" where request.text("conversation_id") == conversation:
            reply(id, result: ["subscription": subscription], to: core)
            snapshot(history, to: core)
        case "send_message" where request.text("conversation_id") == conversation:
            let text = request.text("text")
            DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(200)) {
                reply(id, result: [:], to: core)
                snapshot(history + [message(id: "fixture-sent", text: text, outgoing: true)], to: core)
            }
        case "unsubscribe": reply(id, result: [:], to: core)
        default:
            core.receive(["type": "reply", "re": id, "ok": false,
                          "error": ["message": "Unexpected fixture operation."]])
        }
    }

    private static func reply(_ id: String, result: JSON, to core: Friends) {
        core.receive(["type": "reply", "re": id, "ok": true, "result": result])
    }

    private static func snapshot(_ items: [JSON], to core: Friends) {
        core.receive(["type": "snapshot", "view": "conversation", "subscription": subscription,
                      "data": ["conversation_id": conversation,
                               "header": ["title": "Chat Keyboard Fixture"], "items": items,
                               "composer": ["visible": true, "enabled": true, "max_text_bytes": 4096]]])
    }

    private static func message(id: String, text: String, outgoing: Bool) -> JSON {
        ["kind": "message", "item_id": id, "text": text,
         "direction": outgoing ? "out" : "in", "time_label": "9:41"]
    }
}
