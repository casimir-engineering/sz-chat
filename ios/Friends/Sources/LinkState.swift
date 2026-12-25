import SwiftUI

/// Whether messages of a linked app are coming in, as the library knows it. Nothing here is worked out or kept.
struct LinkState: Equatable {
    enum Kind: String { case ok, starting, down, needsYou = "needs_you" }
    let app: String
    let kind: Kind
    private let since: Int
    private let checked: Int

    init?(_ row: JSON, now: Date) {
        guard let kind = Kind(rawValue:row.text("state")), !row.text("app_id").isEmpty else { return nil }
        app = row.text("app_id")
        // An iPhone that slept still has the last state in memory. An old “connected” is not one.
        let heard = (row["heard_ms"] as? NSNumber)?.doubleValue ?? 0
        self.kind = kind == .ok && heard > 0 && now.timeIntervalSince1970*1000 - heard > 120_000 ? .starting : kind
        since = (row["since_ms"] as? NSNumber)?.intValue ?? 0
        checked = (row["checked_ms"] as? NSNumber)?.intValue ?? 0
    }

    var color: Color { kind == .ok ? .green : kind == .starting ? .orange : .red }
    var urgent: Bool { kind == .down || kind == .needsYou }

    var line: String {
        switch kind {
        case .ok: return checked > 0 ? "Connected · checked \(ChatTime.moment(checked))" : "Connected"
        case .starting: return "Reconnecting…"
        case .down: return (since > 0 ? "No new messages since \(ChatTime.moment(since))." : "No new messages right now.") +
            " They will arrive when the connection is back."
        case .needsYou: return ""
        }
    }

    /// For the tab, in a screen reader.
    var spoken: String {
        switch kind {
        case .ok: return "connected"
        case .starting: return "reconnecting"
        case .down: return "no new messages right now"
        case .needsYou: return "needs you"
        }
    }
}

extension Friends {
    func link(_ app: String, now: Date = Date()) -> LinkState? {
        guard ready else { return nil }
        return list.rows("link_state").first { $0.text("app_id") == app }.flatMap { LinkState($0,now:now) }
    }
}

/// On the icon of the app’s tab.
struct LinkDot: View {
    let state: LinkState
    var body: some View {
        let size: CGFloat = state.urgent ? 13 : 9
        Circle().fill(state.color).frame(width:size,height:size)
            .overlay { if state.urgent { Text(verbatim:"!").shown().font(.system(size:10,weight:.heavy)).foregroundStyle(.white) } }
            .padding(1.5).background(Color(uiColor:.systemBackground),in:Circle())
            .accessibilityHidden(true)
    }
}

/// On top of the app’s own chats.
struct LinkLine: View {
    let app: String
    @EnvironmentObject private var core: Friends
    var body: some View {
        TimelineView(.periodic(from:.now,by:15)) { time in
            if let state = core.link(app,now:time.date) { line(state) }
        }
        .listRowInsets(EdgeInsets(top:8,leading:16,bottom:8,trailing:16)).listRowSeparator(.hidden).listRowBackground(Color.clear)
    }

    private func line(_ state: LinkState) -> some View {
        HStack(alignment:.firstTextBaseline,spacing:7) {
            Circle().fill(state.color).frame(width:8,height:8).accessibilityHidden(true)
            Text(state.line).font(.footnote).foregroundStyle(state.urgent ? .primary : .secondary)
                .fixedSize(horizontal:false,vertical:true)
        }
        .frame(maxWidth:.infinity,alignment:.leading)
    }
}
