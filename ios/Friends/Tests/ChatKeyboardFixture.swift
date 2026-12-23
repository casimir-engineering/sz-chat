import SwiftUI

@main
struct ChatKeyboardFixtureApp: App {
    @StateObject private var core = Friends.shared
    @State private var path: [ChatDestination] = []
    @State private var photoOpen = false

    var body: some Scene {
        WindowGroup {
            Group {
                if ProcessInfo.processInfo.arguments.contains("-image-scan") {
                    Button("Open photo") { photoOpen = true }.sheet(isPresented:$photoOpen) {
                        if ProcessInfo.processInfo.arguments.contains("-no-match") {
                            PrivatePreview(path:ScanFixture.pending.url.path,pending:ScanFixture.pending,
                                           conversation:ChatKeyboardFixture.conversation)
                        } else { PrivatePreview(path:ScanFixture.file) }
                    }
                } else {
                    NavigationStack(path:$path) {
                        if ProcessInfo.processInfo.arguments.contains("-organizer") { ChatList { _ in } }
                        else { Chat(id: ChatKeyboardFixture.conversation) }
                    }
                }
            }.environmentObject(core).modifier(AppearanceModifier())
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

    static func configure(_ core: Friends) {
        if ProcessInfo.processInfo.arguments.contains("-no-match") {
            core.chat = ["conversation_id":conversation,"header":["title":"Garden"]]
        }
        guard ProcessInfo.processInfo.arguments.contains("-organizer") else { return }
        if ProcessInfo.processInfo.arguments.contains("-plugins") {
            core.supportsPlugins = true
            core.refreshApps(now:true)
        }
        core.supportsFolders = true
        core.assistant.refresh(core:core)
        core.folderBook = FolderBook(["revision":0, "folders":[JSON](), "can_undo":false])
        core.groupRows = [["conversation_id":group, "title":"Night sky", "subtitle":"Private group excerpt","group_state":"active"]]
        core.list = ["rows":[["conversation_id":"direct-fixture","title":"Ari","subtitle":"Private note","blocked":false,"drop_label":"Send"],
                             ["conversation_id":"other-fixture","title":"Sam","subtitle":"Hidden","blocked":false,"drop_label":"Send"]]]
    }

    private static var linked = false
    private static var seen = false
    private static var sent = ""
    private static var target = "active"
    private static var filtered = false
    private static var isFull = false
    private static var replyToken = ""

    private static func plugin(_ request: JSON, core: Friends) {
        let id = request.text("id")
        let app = request.text("app_id")
        let thread = request.text("thread_id")
        let query = request.text("query")
        let room = "shared-id"
        let read = seen ? 0 : 2
        func respond(_ data: JSON) { reply(id,result:data,to:core) }
        let instant = 1_798_015_000_000
        switch request.text("type") {
        case "plugin_link", "plugin_apps":
            if request.text("type") == "plugin_link" {
                precondition(app == "desk")
                linked = request.flag("linked")
            }
            let a: JSON = ["app_id":"desk","peer_id":"direct-fixture","name":"Desk","source":"example.desk",
                           "unread":read,"thread_count":2,"linked":linked]
            let b: JSON = ["app_id":"notes","peer_id":"other-fixture","name":"Notes","source":"example.notes",
                           "unread":1,"thread_count":1,"linked":true]
            respond(["apps":[a,b]])
            precondition(core.agentChoices.allSatisfy { $0.id != "direct-fixture" && $0.id != "other-fixture" })
        case "plugin_threads":
            if app == "desk" {
                let thread: JSON = ["thread_id":room,"title":"Garden","sender":"Ada","unread":read,"can_reply":true,
                                    "text":query.isEmpty ? "Ready tomorrow" : "Orchids in bloom",
                                    "timestamp_ms":instant,"match_id":query.isEmpty ? "" : "old"]
                let other: JSON = ["thread_id":"announcements","title":"Updates","text":"Weekly summary","can_reply":false]
                respond(["threads":query.isEmpty ? [thread,other] : [thread],"more":false])
            } else {
                respond(["threads":[["thread_id":room,"title":"Garden","text":"Other app only","unread":1]],"more":false])
            }
        case "plugin_history":
            precondition(thread == room && app == "desk")
            var events: [JSON] = [["seq":1,"text":"Orchids in bloom","timestamp_ms":instant,"outgoing":false,"sender":"Ada"]]
            filtered = !query.isEmpty
            if !filtered {
                isFull = true
                events.append(["seq":2,"text":"Ready tomorrow","timestamp_ms":instant,"outgoing":false,"sender":"Ada"])
                if !sent.isEmpty {
                    events.append(["seq":3,"text":sent,"timestamp_ms":instant,"outgoing":true,"status":"submitted","event_id":replyToken])
                }
            }
            respond(["title":"Garden","event_id":target,"messages":events,"more":false,"can_reply":true])
        case "plugin_read":
            precondition(isFull && !filtered && app == "desk" && thread == room && (request["seq"] as? Int ?? 0) >= 2)
            seen = true
            respond([:])
        case "plugin_reply":
            precondition(app == "desk" && thread == room && !filtered && sent.isEmpty && request.text("event_id") == target)
            if target == "active" {
                target = "changed"
                core.receive(["type":"reply","re":id,"ok":false,"error":["code":"conflict"]])
                return
            }
            replyToken = request.text("client_token")
            precondition(replyToken.count == 32 && replyToken.allSatisfy { $0.isHexDigit && !$0.isUppercase })
            sent = request.text("text")
            respond(["status":"queued"])
        default: preconditionFailure("Unexpected plugin operation")
        }
    }

    static func submit(_ request: JSON, to core: Friends) {
        if request.text("type").hasPrefix("plugin_") { plugin(request,core:core); return }
        let id = request.text("id")
        switch request.text("type") {
        case "assistant_agents":
            let agent: JSON = ["id":"a","version":1,"name":"Assistant","model":"openai/gpt-4.1-mini","grant":AssistantContext().grant]
            reply(id,result:["agents":[agent]],to:core)
            core.assistant.key = "local-test-only"
        case "assistant_agent_save":
            let agent: JSON = ["id":"b","version":2,"name":request.text("name"),"model":request.text("model"),
                               "grant":request.object("grant")]
            reply(id,result:["agent":agent],to:core)
        case "assistant_agent_delete":
            let agent: JSON = ["id":"a","version":1,"name":"Assistant","model":"openai/gpt-4.1-mini","grant":AssistantContext().grant]
            reply(id,result:["agents":[agent]],to:core)
        case "assistant_prepare":
            let chats = request.rows("chats")
            guard chats.count == 2, chats.allSatisfy({ $0.text("title").isEmpty && $0["excerpt"] == nil }),
                  !request.object("once").flag("titles"), !request.object("once").flag("excerpts"),
                  let bytes = try? JSONSerialization.data(withJSONObject:request),
                  let text = String(data:bytes,encoding:.utf8),
                  !["Ari","Night sky","Private note","Private group excerpt"].contains(where:text.contains) else { return }
            reply(id,result:["body":["transport":"fixture"], "ticket":"qa"],to:core)
        case "assistant_plan" where request.text("content") == "fixture-plan" && request.text("ticket") == "qa":
            let ids = request.rows("chats").map { $0.text("id") }
            let action: JSON = ["op":"create", "name":"Research", "chat_ids":ids]
            let control: JSON = ["id":"pin","chat_ids":["direct-fixture"],"value":""]
            reply(id,result:["ticket":"qa","reply":"I can organize those chats.","actions":[action],"controls":[control]],to:core)
        case "chat_folders_apply":
            if request.flag("agent") && (request.text("ticket") != "qa" || request.text("agent_id") != "a") { return }
            guard let action = request.rows("actions").first, action.text("op") == "create" else { return }
            let folder: JSON = ["id":"f1","name":action.text("name"),"chat_ids":action["chat_ids"] ?? []]
            reply(id,result:["revision":1,"folders":[folder],"can_undo":request.flag("agent")],to:core)
        case "chat_folders_undo":
            reply(id,result:["revision":2,"folders":[JSON](),"can_undo":false],to:core)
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
            guard request["offset"] == nil else { return }
            if message == "history-559" {
                reply(id, result:["route":"lan", "forwarded":true], to:core)
                return
            }
            if message == "history-557" {
                let legacy: JSON = [
                    "route":"lan", "prior_route":"bluetooth", "hops":2, "next_offset":32,
                    "message":"PrivateSender", "nodes":[["name":"PrivateSender",
                    "info":"TCP · 192.0.2.5:4444", "address":String(repeating:"cc10",count:16)]]
                ]
                reply(id, result:legacy, to:core)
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
