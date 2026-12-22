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
    static let conversation = "keyboard-fixture"
    private static let subscription = "keyboard-fixture-subscription"
    private static let history: [JSON] = (1...120).map { index in
        message(id: "fixture-\(index)", text: "Earlier message \(index)", outgoing: index.isMultiple(of: 2))
    }

    static func submit(_ request: JSON, to core: Friends) {
        let id = request.text("id")
        switch request.text("type") {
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
