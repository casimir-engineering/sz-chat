import SwiftUI
import UserNotifications

/// On top of an app’s own chats: what comes in the first minutes, the offer to bring older messages, and how far that is.
struct OlderCard: View {
    let app: LinkedApp
    @EnvironmentObject private var core: Friends

    var body: some View {
        if let row = core.older(app.id), let content = content(row) {
            content.listRowInsets(EdgeInsets(top:8,leading:12,bottom:8,trailing:12)).listRowSeparator(.hidden).listRowBackground(Color.clear)
        }
    }

    private func open() { core.bringing = OlderStart(app:app.id) }

    private func content(_ row: OlderImport) -> AnyView? {
        if row.contactsLoading { return AnyView(loading(row)) }
        if row.open {
            guard let words = words(row) else { return nil }
            return AnyView(Button(action:open) {
                HStack(spacing:12) {
                    if words.moves { ProgressView().frame(width:26) }
                    VStack(alignment:.leading,spacing:3) {
                        Text(verbatim:words.title).font(.headline)
                        if !words.text.isEmpty { Text(verbatim:words.text).font(.subheadline).foregroundStyle(.secondary) }
                    }.multilineTextAlignment(.leading).fixedSize(horizontal:false,vertical:true)
                    Spacer(minLength:0)
                    Image(systemName:"chevron.right").shown().font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
                }.frame(maxWidth:.infinity,alignment:.leading).modifier(Box())
            }.buttonStyle(.plain))
        }
        guard row.canStart, row.phase == .none, !row.seen else { return nil }
        return AnyView(offer)
    }

    private func loading(_ row: OlderImport) -> some View {
        TimelineView(.periodic(from:.now,by:30)) { time in
            let long = row.contactsSince > 0 && time.date.timeIntervalSince1970 * 1000 - Double(row.contactsSince) > 900_000
            VStack(alignment:.leading,spacing:10) {
                OlderMark(.looking) { Text(long ? "Still getting your contacts" : "Getting your contacts").shown() }
                Text(long ? "This is taking longer than usual." : "This takes a few minutes. You can close SZ Chat meanwhile.").shown().foregroundStyle(.secondary)
            }.modifier(Box())
        }
    }

    private var offer: some View {
        VStack(alignment:.leading,spacing:8) {
            Words("Your contacts are here").font(.headline).accessibilityAddTraits(.isHeader)
            Words("New messages arrive from now on. Your chats appear one after another over the next hours.")
            Words("Older messages are still only on your phone.")
            OlderMain("Bring older messages",action:open)
            Button { core.seenOlder(app.id) } label: { Words("Later").frame(maxWidth:.infinity,minHeight:44).contentShape(Rectangle()) }
                .buttonStyle(.borderless)
        }.modifier(Box())
    }

    /// `moves`: it goes on without the person.
    private func words(_ row: OlderImport) -> (title: String, text: String, moves: Bool)? {
        switch row.phase {
        case .none: nil
        case .checking,.waiting: ("Waiting for you in \(app.name)","Tap to see what to do there.",false)
        case .running,.quiet: ("Copying older messages","New messages in this tab wait until it is finished.",true)
        case .ended: ("Does \(app.name) say it is finished?","The phone has stopped sending. Tap to answer.",false)
        case .interrupted: ("The copying has stopped","Tap to start again.",false)
        case .expired: ("That took too long","Nothing was copied. Tap to start again.",false)
        case .reading: ("Older messages are coming in","The newest of each chat appear here, chat by chat. This goes on by itself.",true)
        case .done:
            row.filled == 0 ? ("No older messages came","Tap to start again.",false) :
                row.first ? ("Your first chat is here","Tap to bring the others.",false) :
                ("Older messages have arrived",row.filled == 1 ? "The newest ones of 1 chat are here." : "The newest ones of \(row.filled) chats are here.",false)
        }
    }

    private struct Box: ViewModifier {
        func body(content: Content) -> some View {
            content.padding(14).contentShape(Rectangle()).background(Color(uiColor:.secondarySystemBackground),in:RoundedRectangle(cornerRadius:14))
        }
    }
}

/// Below an app in “Linked apps”, also after “Later”.
extension Friends {
    func bringsOlder(_ app: LinkedApp) -> Bool { app.linked && older(app.id).map { $0.canStart || $0.open } == true }
}

struct OlderSetting: View {
    let app: LinkedApp
    @EnvironmentObject private var core: Friends
    var body: some View {
        if core.bringsOlder(app) {
            Button(words:"Bring older messages") { core.bringing = OlderStart(app:app.id) }
                .findable("Bring older messages",first:app.id == core.apps.first(where:core.bringsOlder)?.id)
        }
    }
}

extension PrivateNotifications {
    static func older(_ title: String, _ text: String, app: String) -> UNMutableNotificationContent {
        let content = UNMutableNotificationContent()
        // Its words name the app. Under the app lock they don’t stand outside.
        let hidden = AppLock.shared.on
        content.title = hidden ? "SZ Chat" : title
        content.body = hidden ? "There is news about your older messages" : text
        content.userInfo = ["older":app]
        if sounds { content.sound = .default }
        return content
    }

    /// A tap leads to the page that says how far it is.
    func opensOlder(_ response: UNNotificationResponse, completion: @escaping () -> Void) -> Bool {
        guard let app = response.notification.request.content.userInfo["older"] as? String else { return false }
        Task { @MainActor in
            let core = Friends.shared
            for _ in 0..<80 where !core.ready { try? await Task.sleep(for:.milliseconds(250)) }
            core.alertDestination.send("")
            if core.older(app) != nil { core.bringing = OlderStart(app:app) }
            completion()
        }
        return true
    }
}
