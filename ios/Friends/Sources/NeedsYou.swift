import SwiftUI
import UserNotifications

/// A linked app waits for something only the person can do, such as signing in again.
struct Need: Identifiable, Equatable {
    /// The app it is about, by the ID it has in this profile.
    let app: String
    let id: String
    let name: String
    let title: String
    let text: String
    /// The app on this phone where it is done.
    let door: URL?
    /// Or a chat that has more about it.
    let chat: String
    /// Whether a tap helps. Some things are only good to know here.
    let does: Bool

    init?(_ row: JSON) {
        app = row.text("app_id")
        id = row.text("id")
        name = row.text("app_name")
        title = row.text("title")
        text = row.text("text")
        door = Self.door(row.text("open"))
        chat = row.text("chat")
        does = row.flag("can_tap")
        guard !app.isEmpty, !id.isEmpty, !title.isEmpty else { return nil }
    }

    /// What belongs to the system, the web or a kind of app, as in PROTOCOL.md.
    private static let closed = Set("""
        about addressbook afp aim applescript bitcoin blob callto calshow cid content data dav davs dict ed2k
        ethereum facetime feed file filesystem ftp ftps geo git help http https im intent itms jar javascript
        ldap ldaps lightning magnet mailto maps market message mms mmsto nfs openvpn otpauth package prefs rdp
        resource rtsp shortcuts sip sips smb sms smsto ssh svn szchat szfriends tel telnet telprompt upi vbscript
        view-source vnc webcal wifi wireguard workflow ws wss xmpp ymsgr
        """.split(whereSeparator:\.isWhitespace).map(String.init))
    private static let families = ["android","app-","chrome","com.apple","edge","facetime-","itms-","macappstore","moz-","ms-","otpauth-","safari-","x-"]
    private static let own = Set(((Bundle.main.object(forInfoDictionaryKey:"CFBundleURLTypes") as? [[String:Any]]) ?? [])
        .flatMap { $0["CFBundleURLSchemes"] as? [String] ?? [] }.map { $0.lowercased() })

    /// Only an app’s bare address, never a page, a file, a call or this app itself.
    static func door(_ address: String) -> URL? {
        guard address.range(of:"^[a-z][a-z0-9+.-]{1,30}://$",options:.regularExpression) == address.startIndex..<address.endIndex else { return nil }
        let scheme = String(address.dropLast(3))
        guard !closed.contains(scheme), !families.contains(where:scheme.hasPrefix), !own.contains(scheme) else { return nil }
        return URL(string:address)
    }

    @MainActor func go() { NeedsYou.shared.go(self) }
}

extension Friends {
    var needs: [Need] { ready ? list.rows("needs_you").compactMap(Need.init) : [] }
}

/// What the person tapped, in a notification or in this app, until it is done.
@MainActor
final class NeedsYou: ObservableObject {
    static let shared = NeedsYou()
    struct Door: Equatable { let app: String; let name: String; let url: URL }
    /// The app to open as soon as this one is in front. A notification is tapped before that.
    @Published var door: Door?
    private var core: Friends { Friends.shared }

    func go(_ need: Need, done: @escaping () -> Void = {}) {
        guard need.does else { core.alertDestination.send(""); done(); return }
        tell(need,done:done)
        if let url = need.door { door = Door(app:need.app,name:need.name,url:url) }
        else { core.alertDestination.send(need.chat) }
    }

    /// The app isn’t on this phone. The request stands on top of the chats.
    func failed(_ door: Door) {
        core.alertDestination.send("")
        core.notice = "Open \(door.name.nonempty ?? "the app") on the phone you use it on."
    }

    /// The connection hears of the tap once, never again by itself, so that what waits in the other app is still valid. That app is in front by
    /// then, so this one asks for the time it takes.
    private func tell(_ need: Need, done: @escaping () -> Void) {
        var time = UIBackgroundTaskIdentifier.invalid
        var open = true
        let end = {
            guard open else { return }
            open = false
            done()
            UIApplication.shared.endBackgroundTask(time)
        }
        time = UIApplication.shared.beginBackgroundTask(withName:"Needs you") { MainActor.assumeIsolated { end() } }
        Task {
            for _ in 0..<80 where !core.ready { try? await Task.sleep(for:.milliseconds(250)) }
            guard core.ready else { end(); return }
            core.call("needs_you_tap",["app_id":need.app,"event_id":need.id],showResultMessage:false,failure:{ _ in end() }) { _ in
                // It goes out once there is a connection.
                Task { try? await Task.sleep(for:.seconds(8)); end() }
            }
        }
    }
}

struct OpensNeeded: ViewModifier {
    let active: Bool
    @ObservedObject private var needs = NeedsYou.shared
    @Environment(\.openURL) private var openURL

    func body(content: Content) -> some View {
        content.onChange(of:active ? needs.door : nil,initial:true) { _,door in
            guard let door else { return }
            needs.door = nil
            openURL(door.url) { opened in if !opened { needs.failed(door) } }
        }
    }
}

/// A button only where a tap leads somewhere. Elsewhere the words count, so they aren’t dimmed like a disabled one.
private struct Tap<Content: View>: View {
    let need: Need
    let leads: Bool
    @ViewBuilder let content: Content
    var body: some View {
        if leads { Button { need.go() } label: { content }.buttonStyle(.plain) }
        else { content.accessibilityElement(children:.combine) }
    }
}

/// On top of the chats, for as long as it is needed.
struct NeedCard: View {
    let need: Need
    @EnvironmentObject private var core: Friends

    var body: some View {
        Tap(need:need,leads:need.does) {
            HStack(spacing:12) {
                AppIcon(name:need.name,size:44,icon:core.linkedApps.first { $0.id == need.app }?.icon ?? "")
                VStack(alignment:.leading,spacing:3) {
                    Text(verbatim:need.title).font(.headline)
                    if !need.text.isEmpty { Text(verbatim:need.text).font(.subheadline).foregroundStyle(.secondary) }
                }.multilineTextAlignment(.leading).fixedSize(horizontal:false,vertical:true)
                Spacer(minLength:0)
                if need.does { Image(systemName:"chevron.right").shown().font(.footnote.weight(.semibold)).foregroundStyle(.secondary) }
            }
            .padding(12).contentShape(Rectangle())
            .background(Color.orange.opacity(0.16),in:RoundedRectangle(cornerRadius:14))
            .overlay(RoundedRectangle(cornerRadius:14).strokeBorder(Color.orange.opacity(0.55)))
        }
        .listRowInsets(EdgeInsets(top:8,leading:12,bottom:8,trailing:12)).listRowSeparator(.hidden).listRowBackground(Color.clear)
    }
}

/// The same above the message field of that app’s chats.
struct NeedLine: View {
    let need: Need
    /// The chat it stands in, which may be the one with more about it.
    let here: String
    var body: some View {
        let leads = need.does && (need.door != nil || need.chat != here)
        return Tap(need:need,leads:leads) {
            HStack(spacing:8) {
                Image(systemName:"exclamationmark.circle.fill").shown().foregroundStyle(.orange)
                Text(verbatim:need.title).font(.subheadline.weight(.medium)).lineLimit(1).minimumScaleFactor(0.8)
                Spacer(minLength:0)
                if leads { Image(systemName:"chevron.right").shown().font(.caption.weight(.semibold)).foregroundStyle(.secondary) }
            }.padding(.horizontal,6).frame(minHeight:36).contentShape(Rectangle())
        }
    }
}

extension PrivateNotifications {
    /// `row` is the request as the list of chats has it.
    static func content(title: String, text: String, row: Need) -> UNMutableNotificationContent {
        let content = UNMutableNotificationContent()
        // The app writes these words itself. Under the app lock none of them stand outside.
        let hidden = AppLock.shared.on
        content.title = hidden ? "SZ Chat" : title
        content.body = hidden ? "A linked app needs something from you" : text
        content.userInfo = ["need":["app_id":row.app,"app_name":row.name,"id":row.id,"title":title,
                                    "open":row.door?.absoluteString ?? "","chat":row.chat,"can_tap":row.does]]
        if sounds { content.sound = .default }
        return content
    }

    /// Whether the tapped notification was such a one.
    func opensNeed(_ response: UNNotificationResponse, completion: @escaping () -> Void) -> Bool {
        guard let row = response.notification.request.content.userInfo["need"] as? JSON, let need = Need(row) else { return false }
        Task { @MainActor in NeedsYou.shared.go(need,done:completion) }
        return true
    }
}
