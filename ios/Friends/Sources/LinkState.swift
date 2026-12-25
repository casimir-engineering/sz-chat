import SwiftUI

/// Whether messages of a linked app are coming in, as the library knows it. Nothing here is worked out or kept.
struct LinkState: Equatable {
    enum Kind: String { case ok, starting, down, needsYou = "needs_you" }
    let app: String
    let kind: Kind
    private let since: Int
    private let checked: Int
    /// Why, where the library knows.
    private let cause: String

    init?(_ row: JSON, now: Date) {
        guard let kind = Kind(rawValue:row.text("state")), !row.text("app_id").isEmpty else { return nil }
        app = row.text("app_id")
        // An iPhone that slept still has the last state in memory. An old “connected” is not one.
        let heard = (row["heard_ms"] as? NSNumber)?.doubleValue ?? 0
        self.kind = kind == .ok && heard > 0 && now.timeIntervalSince1970*1000 - heard > 120_000 ? .starting : kind
        since = (row["since_ms"] as? NSNumber)?.intValue ?? 0
        checked = (row["checked_ms"] as? NSNumber)?.intValue ?? 0
        cause = row.text("cause")
    }

    var color: Color { kind == .ok ? .green : kind == .starting ? .orange : .red }
    var urgent: Bool { kind == .down || kind == .needsYou }

    var line: String {
        switch kind {
        case .ok: return checked > 0 ? "Connected · checked \(ChatTime.moment(checked))" : "Connected"
        case .starting: return "Checking the connection. Messages can come a little late."
        case .down: return sentence
        case .needsYou: return ""
        }
    }

    var title: String {
        switch kind {
        case .ok: return "Connected"
        case .starting: return "Checking the connection"
        case .down: return "Not connected"
        case .needsYou: return "Needs you"
        }
    }

    /// Whether messages arrive.
    var sentence: String {
        switch kind {
        case .ok: return "New messages arrive right away."
        case .starting: return "Messages can come a little late. You don’t need to do anything."
        case .down: return (since > 0 ? "No new messages since \(ChatTime.moment(since))." : "No new messages right now.") +
            " They will arrive when the connection is back."
        case .needsYou: return ""
        }
    }

    /// `name`: the app’s own.
    func more(_ name: String, now: Date) -> [String] {
        let sending = "Messages you send now go out by themselves once the connection is back."
        switch kind {
        case .ok: return checked > 0 ? ["Last checked at \(ChatTime.clock(checked))."] : []
        case .starting: return [sending] + (since > 0 ? ["Since \(ChatTime.moment(since))."] : [])
        case .down:
            // What waits longer than a day counts as not sent.
            return (since > 0 && now.timeIntervalSince1970*1000 - Double(since) < 86_400_000 ? [sending] : []) +
                [cause == "app" ? "The computer you connected \(name) on can be reached. Check there that \(name) is open and signed in."
                 : "If this takes long, check that the computer you connected \(name) on is switched on, awake and has internet."]
        case .needsYou: return []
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

/// Answers whether messages arrive. It follows the state while it is open.
struct LinkSheet: View {
    let app: LinkedApp
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @State private var height: CGFloat = 320

    var body: some View {
        TimelineView(.periodic(from:.now,by:15)) { time in
            ScrollView {
                VStack(alignment:.leading,spacing:10) {
                    let state = core.link(app.id,now:time.date)
                    HStack(spacing:14) {
                        AppIcon(name:app.name,size:44,icon:app.icon)
                        VStack(alignment:.leading,spacing:2) {
                            Text(verbatim:app.name).font(.title3.weight(.semibold)).lineLimit(1).accessibilityAddTraits(.isHeader)
                            if let state {
                                HStack(spacing:4) {
                                    LinkDot(state:state)
                                    Text(state.title).shown().font(.subheadline).foregroundStyle(.secondary)
                                }.accessibilityElement(children:.combine)
                            }
                        }
                    }.padding(.bottom,8)
                    if let state {
                        Text(state.sentence).shown()
                        ForEach(state.more(app.name,now:time.date),id:\.self) { Text(verbatim:$0).font(.subheadline).foregroundStyle(.secondary) }
                    }
                }
                .fixedSize(horizontal:false,vertical:true).frame(maxWidth:.infinity,alignment:.leading)
                .padding(.horizontal,20).padding(.top,30).padding(.bottom,16)
                .onGeometryChange(for:CGFloat.self) { $0.size.height } action: { height = $0 }
            }.scrollBounceBehavior(.basedOnSize)
        }
        .screenMark("Connection")
        .presentationDetents([.height(height)]).presentationDragIndicator(.visible)
        .accessibilityAction(.escape) { dismiss() }
        // The card in the list says what to do then.
        .onChange(of:core.link(app.id)?.kind) { _,kind in if kind == nil || kind == .needsYou { dismiss() } }
    }
}

/// On top of the app’s own chats.
struct LinkLine: View {
    let app: String
    let open: () -> Void
    @EnvironmentObject private var core: Friends
    var body: some View {
        TimelineView(.periodic(from:.now,by:15)) { time in
            if let state = core.link(app,now:time.date) { line(state) }
        }
        .listRowInsets(EdgeInsets(top:8,leading:16,bottom:8,trailing:16)).listRowSeparator(.hidden).listRowBackground(Color.clear)
    }

    private func line(_ state: LinkState) -> some View {
        Button(action:open) {
            HStack(alignment:.firstTextBaseline,spacing:7) {
                Circle().fill(state.color).frame(width:8,height:8).accessibilityHidden(true)
                Text(state.line).font(.footnote).foregroundStyle(state.urgent ? Color.red : .secondary)
                    .multilineTextAlignment(.leading).fixedSize(horizontal:false,vertical:true)
            }
            .frame(maxWidth:.infinity,alignment:.leading).contentShape(Rectangle())
        }.buttonStyle(.plain).accessibilityHint("About the connection")
    }
}
