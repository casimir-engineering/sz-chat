import SwiftUI

struct RouteBadge: View {
    let route: Route

    init(_ data: JSON) { route = Route(data) }

    private func icon(_ method: String) -> (String, Color) {
        switch method {
        case "lan": return ("wifi", .green)
        case "p2p_wifi": return ("personalhotspot", .teal)
        case "internet": return ("globe", .purple)
        case "relay": return ("server.rack", .blue)
        case "bluetooth": return ("", .orange)
        case "connecting": return ("globe.desk", .secondary)
        default: return ("circle.slash", .secondary)
        }
    }

    var body: some View {
        HStack(spacing: 3) {
            ForEach(route.indicators, id: \.method) { indicator in
                let spec = icon(indicator.method)
                Group {
                    if indicator.method == "bluetooth" {
                        Path { p in
                            p.move(to: CGPoint(x: 0, y: 3))
                            for point in [(8, 10), (4, 13), (4, 1), (8, 4), (0, 11)] {
                                p.addLine(to: CGPoint(x: point.0, y: point.1))
                            }
                        }
                        .stroke(lineWidth: 1.4).frame(width: 9, height: 14)
                    } else {
                        Image(systemName: spec.0).shown()
                    }
                }
                .font(.system(size: 12, weight: .semibold))
                .overlay(alignment: .bottomTrailing) {
                    if indicator.vpn {
                        Image(systemName: "shield.fill").shown().font(.system(size: 8))
                            .background(.background, in: Circle()).offset(x: 2, y: 2)
                    }
                }
                .foregroundStyle(indicator.busy ? spec.1 : Color.secondary)
                .opacity(route.connected ? 1 : 0.65)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(route.label)
        .accessibilityHidden(route.indicators.isEmpty)
        .help(route.label)
    }
}
