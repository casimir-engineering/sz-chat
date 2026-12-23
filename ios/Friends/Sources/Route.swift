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
struct MessageInfo {
    struct Node: Equatable {
        let name: String
        let address: String
        let info: String

        /// A system-inserted hyphen can be mistaken for part of the address.
        var displayAddress: String {
            guard address.utf8.count == 64, address.allSatisfy(\.isHexDigit) else { return address }
            let bytes = Array(address.utf8)
            return stride(from: 0, to: 64, by: 8).map { index in
                let separator = index == 0 ? "" : (index == 32 ? "\n" : "\u{200B}")
                return separator + String(decoding: bytes[index..<(index + 8)], as: UTF8.self)
            }.joined()
        }
    }

    let route: String
    let hops: Int?
    let nodes: [Node]
    let offset: Int
    let nextOffset: Int?
    var previousOffset: Int? { offset > 0 ? max(0, offset - 32) : nil }

    init(_ result: JSON, debug: Bool, offset: Int = 0) {
        self.offset = debug ? offset : 0
        nextOffset = (result["next_offset"] as? Int).flatMap { debug && $0 > offset ? $0 : nil }
        let last = Self.label(result.text("route"))
        if let prior = result["prior_route"] as? String, !prior.isEmpty {
            route = Self.label(prior) + " → " + last
        } else { route = last }
        hops = (result["hops"] as? Int).flatMap { $0 >= 0 ? $0 : nil }
        nodes = debug ? result.rows("nodes").compactMap { row in
            let node = Node(name: row.text("name"), address: row.text("address"), info: row.text("info"))
            return node.name.isEmpty && node.address.isEmpty && node.info.isEmpty ? nil : node
        } : []
    }

    private static func label(_ key: String) -> String {
        switch key {
        case "bluetooth": return "Bluetooth"
        case "lan": return "Local network"
        case "p2p_wifi": return "Peer-to-peer Wi-Fi"
        case "internet": return "Internet"
        case "relay": return "Relay"
        case "mailbox": return "Mailbox"
        case "mixed": return "Multiple routes"
        default: return "Unknown"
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
