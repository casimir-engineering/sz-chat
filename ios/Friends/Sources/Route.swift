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
