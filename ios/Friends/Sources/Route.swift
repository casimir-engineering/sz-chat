import Foundation

struct Route: Equatable {
    struct Indicator: Equatable {
        let method: String
        let busy: Bool
        let vpn: Bool
    }

    let indicators: [Indicator]
    let label: String
    let connected: Bool

    init(_ route: [String: Any]) {
        let kind = route["kind"] as? String ?? ""
        connected = ["online", "local"].contains(kind)
        let methods = ["lan", "p2p_wifi", "internet", "bluetooth", "relay"]
        let vpn = route["vpn"] as? [String: Bool] ?? [:]
        let protected = vpn["ours"] == true || vpn["theirs"] == true
        var icons: [Indicator] = []
        func add(_ method: String, _ busy: Bool) {
            guard !icons.contains(where: { $0.method == method }) else { return }
            icons.append(Indicator(method: method, busy: busy, vpn: protected && ["internet","relay"].contains(method)))
        }
        if connected {
            for item in route["live_routes"] as? [[String: String]] ?? [] {
                guard let method = item["method"], methods.contains(method) else { continue }
                add(method, item["state"] == "carrying")
            }
            if icons.isEmpty {
                let moving = route["moving"] as? [String] ?? []
                let carried = route["carried"] as? [String] ?? []
                let primary = route["method"] as? String ?? ""
                let fallback = methods.contains(primary) ? primary : (kind == "local" ? "lan" : "internet")
                for method in (carried.isEmpty ? [fallback] : carried) + moving where methods.contains(method) {
                    add(method, moving.contains(method))
                }
            }
        } else if kind == "offline" || kind == "connecting" {
            add(kind, false)
        }
        indicators = icons
        label = [route["label"], route["moving_label"]].compactMap { $0 as? String }.filter { !$0.isEmpty }.joined(separator: ", ")
    }
}

/// A message can arrive by a different link than the chat's current route.
struct MessageInfo: Equatable {
    let route: String
    let forwarded: Bool
    let hops: Int?

    init(_ result: JSON) {
        let transport = Self.transport(result.text("route"))
        route = transport.label
        // Older helpers included a combined count. Detect the marker without
        // reading the previous transport or retaining the reply.
        forwarded = result.flag("forwarded") || result.keys.contains("prior_route")
        guard !forwarded, let valid = transport.validHops, let number = result["hops"] as? NSNumber,
              CFGetTypeID(number) != CFBooleanGetTypeID(), !CFNumberIsFloatType(number),
              let count = number as? Int, valid.contains(count) else {
            hops = nil
            return
        }
        hops = count
    }

    private static func transport(_ key: String) -> (label: String, validHops: ClosedRange<Int>?) {
        switch key {
        case "bluetooth": return ("Bluetooth", 1...7)
        case "lan": return ("Local network", 1...1)
        case "p2p_wifi": return ("Peer-to-peer Wi-Fi", 1...1)
        case "internet": return ("Internet", 1...1)
        case "relay": return ("Relay", 2...3)
        case "mailbox": return ("Mailbox", 2...2)
        case "mixed": return ("Multiple routes", 1...7)
        default: return ("Unknown", nil)
        }
    }

    struct Request: Identifiable {
        var id: String { fields.text("message_id") }
        let conversation: String
        let fields: JSON
        init?(conversation: String, item: JSON) {
            guard ["message", "transfer", "file"].contains(item.text("kind")), !conversation.isEmpty else { return nil }
            self.conversation = conversation
            if let raw = GroupChat.rawID(conversation) {
                guard !item.text("history_id").isEmpty else { return nil }
                fields = ["group_id": raw, "message_id": item.text("history_id")]
            } else {
                guard !conversation.hasPrefix("group:"), !item.text("item_id").isEmpty else { return nil }
                fields = ["conversation_id": conversation, "message_id": item.text("item_id")]
            }
        }
    }
}
