import AVFAudio
import SwiftUI
import UserNotifications

/// What iOS lets SZ Chat do while nobody looks at it. iOS asks each question once; after that only its Settings
/// change the answer.
@MainActor final class Permissions: ObservableObject {
    static let shared = Permissions()
    enum Question { case notifications, microphone }

    /// Nothing until iOS has said it.
    @Published private(set) var notifications: UNAuthorizationStatus?
    /// A question of iOS is over the chats, which stay visible below it.
    @Published private(set) var asking = false
    /// By itself the app asks at most once each time it runs, whatever iOS makes of it.
    private var asked = Set<Question>()
    @Published private(set) var putAway = UserDefaults.standard.bool(forKey:Permissions.away)
    private static let away = "notificationsOffPutAway"

    func refresh() {
        UNUserNotificationCenter.current().getNotificationSettings { settings in
            let status = settings.authorizationStatus
            Task { @MainActor in if self.notifications != status { self.notifications = status } }
        }
    }

    func ask(_ question: Question) {
        guard !asking else { return }
        asking = true
        asked.insert(question)
        switch question {
        case .notifications:
            UNUserNotificationCenter.current().requestAuthorization(options:[.alert,.sound,.badge]) { allowed, _ in
                Task { @MainActor in
                    self.asking = false
                    self.refresh()
                    PushWake.shared.answered(allowed)
                    FriendsNotifications.shared.report()
                }
            }
        case .microphone:
            AVAudioApplication.requestRecordPermission { _ in Task { @MainActor in self.asking = false } }
        }
    }

    func putAwayForGood() {
        UserDefaults.standard.set(true,forKey:Self.away)
        putAway = true
    }

    /// Notifications are wanted here, and iOS doesn’t show them.
    func off(_ core: Friends) -> Bool { notifications == .denied && Self.wanted(core) }

    fileprivate static func wanted(_ core: Friends) -> Bool {
        core.settings.object("notifications").object("enabled").flag("value")
    }

    /// The microphone comes once there is a friend who can call: a call answered on the lock screen can’t ask for it.
    fileprivate func next(_ core: Friends) -> Question? {
        guard let notifications, !asking, core.ready, core.chatsReady, core.pushAccount != nil,
              !core.settings.object("notifications").isEmpty else { return nil }
        if notifications == .notDetermined && Self.wanted(core) && !asked.contains(.notifications) { return .notifications }
        guard core.supportsCalls, !asked.contains(.microphone), AVAudioApplication.shared.recordPermission == .undetermined,
              !ContactPerson.friends(core.personRows).isEmpty else { return nil }
        return .microphone
    }
}

/// Asks by itself on the list of chats, one question after the other, never over anything else.
struct AsksPermissions: ViewModifier {
    /// Whether the list is what the person looks at.
    let here: Bool
    /// The app is in front.
    let active: Bool
    @EnvironmentObject private var core: Friends
    @ObservedObject private var permissions = Permissions.shared

    private var free: Bool {
        let windows = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }
        return core.notice == nil && !core.scanning && DirectCalls.shared.idleForRelay
            && !windows.contains { $0.rootViewController?.presentedViewController != nil }
    }

    func body(content: Content) -> some View {
        let question = here ? permissions.next(core) : nil
        content
            .onChange(of:active,initial:true) { _,active in if active { permissions.refresh() } }
            // Coming back from Settings, the row is gone before the chats are seen.
            .onReceive(NotificationCenter.default.publisher(for:UIApplication.willEnterForegroundNotification)) { _ in permissions.refresh() }
            .task(id:question) {
                guard let question else { return }
                // Something may be opening or closing just now.
                var quiet = 0
                while quiet < 3 {
                    guard (try? await Task.sleep(for:.milliseconds(400))) != nil else { return }
                    quiet = free ? quiet + 1 : 0
                }
                permissions.ask(question)
            }
    }
}

/// Above the chats, and at the top of the notification settings, while iOS shows no notifications.
struct NotificationsOff: View {
    /// Only above the chats.
    var closes = false
    @ObservedObject private var permissions = Permissions.shared
    @Environment(\.openURL) private var openURL

    var body: some View {
        HStack(alignment:.top,spacing:0) {
            Button {
                if let settings = URL(string:UIApplication.openSettingsURLString) { openURL(settings) }
            } label: {
                HStack(alignment:.top,spacing:12) {
                    Image(systemName:"bell.slash.fill").shown().foregroundStyle(.orange).accessibilityHidden(true)
                    VStack(alignment:.leading,spacing:4) {
                        Words("You won’t notice new messages while SZ Chat is closed.").foregroundStyle(Color.primary)
                        Words("Turn on notifications").fontWeight(.semibold).foregroundStyle(.tint)
                    }.font(.subheadline).multilineTextAlignment(.leading).fixedSize(horizontal:false,vertical:true)
                    Spacer(minLength:0)
                }.padding(.vertical,closes ? 12 : 4).contentShape(Rectangle())
            }.buttonStyle(.borderless).accessibilityHint("Opens iPhone Settings")
            if closes {
                Button { withAnimation { permissions.putAwayForGood() } } label: {
                    Image(systemName:"xmark").shown().font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
                        .frame(width:44,height:44)
                }.buttonStyle(.borderless).accessibilityLabel("Close")
            }
        }
        .padding(.leading,closes ? 12 : 0)
        .background { if closes { RoundedRectangle(cornerRadius:14).fill(Color.orange.opacity(0.16)) } }
    }
}
