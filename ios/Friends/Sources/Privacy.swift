import CryptoKit
import SwiftUI
import UIKit
import UserNotifications

final class PrivacyDelegate: NSObject, UIApplicationDelegate {
    func application(_ application: UIApplication, shouldAllowExtensionPointIdentifier identifier: UIApplication.ExtensionPointIdentifier) -> Bool {
        identifier != .keyboard
    }

    func application(_ application: UIApplication, didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]?) -> Bool {
        AppLock.shared.install()
        AppPlace.watch()
        PrivateNotifications.shared.install()
        PushWake.shared.launch()
        Leaving.shared.install()
        IconNumber.shared.install()
        return true
    }

    func application(_ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken token: Data) {
        PushWake.shared.remoteToken(token)
    }

    func application(_ application: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: Error) {
        PushWake.shared.remoteToken(nil)
    }

    func application(_ application: UIApplication, didReceiveRemoteNotification userInfo: [AnyHashable: Any],
                     fetchCompletionHandler completionHandler: @escaping (UIBackgroundFetchResult) -> Void) {
        PushWake.shared.receiveMessage(userInfo, completion: completionHandler)
    }
}

/// The notification carries an opaque, account-scoped identifier. Resolve it
/// from the current account's chat list after unlock, even on a cold start.
final class PrivateNotifications {
    static let shared = PrivateNotifications()
    private let center = UNUserNotificationCenter.current()
    private struct Response {
        let id: String
        let action: String
        let cursor: String?
        let text: String
        let completion: Completion
        // Known only for an alert shown before the saved state could be opened.
        let thread: String?
        let token = UUID().uuidString
    }

    /// A cold notification action gets one completion, after the helper replies
    /// or a bounded timeout if the account is unavailable.
    private final class Completion {
        private var callback: (() -> Void)?
        var finished: Bool { callback == nil }
        init(_ callback: @escaping () -> Void) { self.callback = callback }
        func finish() {
            let work = callback
            callback = nil
            work?()
        }
    }

    private var pending = [Response]()
    // Replies handed to Friends, by token, until it confirms or refuses them.
    private var sending = [String: (reply: Response, chat: String)]()
    private var transient = [String:String]()
    struct Post: Decodable {
        let thread: String
        let channel: String
        let kind: String
        let reply: [String:String]?
        let silent: Bool?
        let history_id: String?
        /// `missed_call`: not a message.
        let event: String?
        // Of a linked app that needs the person.
        let title: String?
        let body: String?
        let needs_you: Row?
        struct Row: Decodable { let app_id: String; let app_name: String?; let id: String; let open: String?; let chat: String?; let can_tap: Bool? }
        /// How far the older messages of a linked app are.
        let history_import: Import?
        struct Import: Decodable { let app_id: String }
        /// Missing in a linked app when somebody accepted and there is no chat with them yet.
        let conversation_id: String?
    }

    func install() {
        FriendsNotifications.shared.install()
        let reply = UNTextInputNotificationAction(identifier: "reply", title: "Reply",
            options: [.authenticationRequired, .foreground], textInputButtonTitle: "Send", textInputPlaceholder: "Message")
        let read = UNNotificationAction(identifier: "read", title: "Mark as read", options: [.authenticationRequired])
        func category(_ name: String, _ actions: [UNNotificationAction]) -> UNNotificationCategory {
            UNNotificationCategory(identifier: name, actions: actions, intentIdentifiers: [])
        }
        // “New message” has said what it can once the app is open.
        NotificationCenter.default.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil,
                                               queue: .main) { [weak self] _ in self?.withdrawAnnouncements() }
        center.setNotificationCategories([category("chat", [reply,read]), category("group", [reply,read]),
                                          category("file", [read]), category("request", []), category("contact", [])])
    }

    private func tag(_ thread: String) -> String? {
        // The saved state can’t be opened while the phone is locked. A name of its own each time would leave several
        // notices of one chat.
        NoticeNames.name(thread, account: Friends.shared.folderAccount) ?? Friends.shared.vault?.alertID(thread: thread)
    }

    func post(_ invoke: Invoke) throws {
        let post = try invoke.parseArgs(Post.self)
        let thread = post.thread
        let id = tag(thread) ?? transient[thread] ?? UUID().uuidString
        if Friends.shared.vault == nil { transient[thread] = id }
        if post.kind == "needs_you" {
            guard let title = post.title, let row = post.needs_you,
                  let need = Need(["app_id": row.app_id, "app_name": row.app_name ?? "", "id": row.id, "title": title,
                                   "open": row.open ?? "", "chat": row.chat ?? "", "can_tap": row.can_tap == true]) else { invoke.resolve(["done": false]); return }
            // Not told by “New message” before: that said nothing of this.
            center.add(UNNotificationRequest(identifier: id, content: Self.content(title: title, text: post.body ?? "", row: need),
                                             trigger: nil)) { error in invoke.resolve(["done": error == nil]) }
            return
        }
        if post.kind == "history_import" {
            guard let title = post.title, let app = post.history_import?.app_id else { invoke.resolve(["done": false]); return }
            center.add(UNNotificationRequest(identifier: id, content: Self.older(title, post.body ?? "", app: app), trigger: nil)) { error in
                invoke.resolve(["done": error == nil])
            }
            return
        }
        let content = UNMutableNotificationContent()
        content.title = "SZ Chat"
        content.body = Self.summary(post)
        let replacing = announcement.flatMap { Date() < $0.until ? $0 : nil }
        if let replacing {
            // The person was already told. This one takes its place in the list, with others that came along with it.
            // What is written later makes itself heard again.
            announcement?.until = min(replacing.until, Date().addingTimeInterval(2))
            content.interruptionLevel = .passive
        } else if post.silent != true && Self.sounds {
            content.sound = .default
        }
        Self.address(content, post)
        center.add(UNNotificationRequest(identifier: id, content: content, trigger: nil)) { error in
            if error == nil, let replacing { self.withdrawAnnouncements(until: replacing.came) }
            invoke.resolve(["done": error == nil])
        }
    }

    /// What can be done from the notification, and up to which message.
    private static func address(_ content: UNMutableNotificationContent, _ post: Post) {
        if post.kind == "join" { content.categoryIdentifier = "request" }
        else if post.channel == "requests" { content.categoryIdentifier = "contact"; mark(content, post) }
        else if post.kind == "group" {
            content.categoryIdentifier = "group"
            if let history = post.history_id {
                content.targetContentIdentifier = Friends.shared.vault?.groupAlertCursor(thread: post.thread, history: history)
            }
        }
        else if !Friends.shared.carrierIDs.contains(post.thread) {
            content.categoryIdentifier = post.reply != nil ? "chat" : "file"
        }
    }

    static var sounds: Bool { UserDefaults.standard.object(forKey: "messageSounds") as? Bool ?? true }

    /// The host’s “New message” that is on screen while the app fetches what it was about.
    private var announcement: (event: String, came: Date, until: Date)?

    static func isAnnouncement(_ notification: UNNotification) -> Bool {
        notification.request.trigger is UNPushNotificationTrigger
    }

    func announced(_ hint: PushEnvelope, came: Date) {
        // While the app is open, the host’s alert isn’t shown at all.
        guard UIApplication.shared.applicationState != .active else { return }
        announcement = (hint.event, came, .distantFuture)
    }

    /// The messages are here, so their own notifications replace every “New message” up to this one.
    func replaced(came: Date) { withdrawAnnouncements(until: came) }

    /// The app stopped looking for the messages of this “New message”.
    func settled(_ hint: PushEnvelope) {
        if announcement?.event == hint.event { announcement = nil }
    }

    private func withdrawAnnouncements(until came: Date = .distantFuture) {
        center.getDeliveredNotifications { shown in
            let ids = shown.filter { Self.isAnnouncement($0) && $0.date <= came }.map(\.request.identifier)
            if !ids.isEmpty { self.center.removeDeliveredNotifications(withIdentifiers: ids) }
        }
    }

    private static func summary(_ post: Post) -> String {
        if post.event == "missed_call" { return "Missed call" }
        switch post.kind {
        case "message": return "New message"
        case "group": return "New group message"
        case "file": return "New file"
        case "request": return !withoutChat(post) && post.thread.hasPrefix("request:") ? "New friend request" : "Friend request update"
        case "join": return "A device is asking to use your profile"
        default: return "Open SZ Chat to see what’s new"
        }
    }

    func clear(_ thread: String) {
        // Also what a version before this one posted.
        let ids = [tag(thread),Friends.shared.vault?.alertID(thread: thread),transient.removeValue(forKey: thread)].compactMap { $0 }
        MissedCalls.looked(at: thread)
        center.removePendingNotificationRequests(withIdentifiers: ids)
        center.removeDeliveredNotifications(withIdentifiers: ids)
    }

    private struct Withdrawal: Decodable {
        let thread: String
        /// What the chat’s notifications still say after a message was taken back.
        let left: [Post]?
    }

    func withdraw(_ invoke: Invoke) throws {
        let gone = try invoke.parseArgs(Withdrawal.self)
        guard let last = gone.left?.last else {
            clear(gone.thread)
            invoke.resolve(["done": true])
            return
        }
        // One notification stands for the whole chat. It changes only if it is still there, and without a sound.
        guard let id = tag(gone.thread) ?? transient[gone.thread] else { invoke.resolve(["done": true]); return }
        center.getDeliveredNotifications { shown in
            guard let old = shown.first(where: { $0.request.identifier == id })?.request.content,
                  let content = old.mutableCopy() as? UNMutableNotificationContent else {
                invoke.resolve(["done": true])
                return
            }
            DispatchQueue.main.async {
                content.body = Self.summary(last)
                content.sound = nil
                content.interruptionLevel = .passive
                Self.address(content, last)
                self.center.add(UNNotificationRequest(identifier: id, content: content, trigger: nil)) { error in
                    invoke.resolve(["done": error == nil])
                }
            }
        }
    }

    func respond(_ response: UNNotificationResponse, completion: @escaping () -> Void = {}) {
        let action = response.actionIdentifier
        if action == UNNotificationDefaultActionIdentifier, opensNeed(response, completion: completion) || opensOlder(response, completion: completion) || opensAccepted(response, completion: completion) { return }
        guard [UNNotificationDefaultActionIdentifier, "read", "reply"].contains(action) else { completion(); return }
        let text = (response as? UNTextInputNotificationResponse)?.userText ?? ""
        if action == "reply" && text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { completion(); return }
        let request = response.notification.request
        #if SZ_ADHOC
        if request.identifier == AppUpdates.refreshID {
            if action == UNNotificationDefaultActionIdentifier { Task { @MainActor in AppUpdates.shared.wanted = true } }
            completion()
            return
        }
        #endif
        // “New message” doesn’t know its chat. The list shows which one has it.
        if request.content.categoryIdentifier == "request" || Self.isAnnouncement(response.notification) {
            Friends.shared.alertDestination.send("")
            completion()
            return
        }
        let handler = Completion(completion)
        pending.append(Response(id: MissedCalls.chat(request) ?? request.identifier, action: action,
                                cursor: request.content.targetContentIdentifier, text: text, completion: handler,
                                thread: transient.first { $0.value == request.identifier }?.key))
        DispatchQueue.main.asyncAfter(deadline: .now()+15) { [weak self] in
            handler.finish()
            guard let self else { return }
            // A reply stays until its chat is known, then moves to that chat's draft.
            self.pending.removeAll { $0.completion.finished && $0.action != "reply" }
            if let reply = self.pending.first(where: { $0.completion === handler }) {
                Friends.shared.notice = "Your reply hasn’t been sent. You wrote: “\(reply.text)”"
            }
        }
        deliver()
    }

    func reset() {
        transient.removeAll()
        for response in pending { response.completion.finish() }
        pending.removeAll { $0.action != "reply" }
        let interrupted = sending.values
        sending.removeAll()
        for item in interrupted {
            keep(item.reply, in: item.chat)
            item.reply.completion.finish()
        }
    }

    private func settle(_ item: Response, sent: Bool) {
        guard let chat = sending.removeValue(forKey: item.token)?.chat else { return }
        if !sent { keep(item, in: chat) }
        item.completion.finish()
    }

    /// An unsent reply goes to the chat's draft, after anything already written there.
    private func keep(_ item: Response, in id: String) {
        let core = Friends.shared
        let row = (core.groupRows + core.list.rows("rows")).first { $0.text("conversation_id") == id }
        // The same token prevents a second copy if the reply did go out after all.
        var draft = Draft(body: item.text, token: item.token)
        if let old = core.local.drafts[id] {
            draft = Draft(body: old.body.isEmpty ? item.text : old.body + "\n" + item.text, quote: old.quote)
        }
        core.edit { $0.update(draft, in: id) }
        let name = row?.text("title").nonempty.map { " to \($0)" } ?? ""
        core.notice = "Your reply\(name) wasn’t sent. It’s in that chat’s message box."
    }

    func deliver() {
        let core = Friends.shared
        guard !pending.isEmpty, core.ready, let storage = core.vault,
              UIApplication.shared.isProtectedDataAvailable else { return }
        let rows = core.list.rows("rows") + core.groupRows
        let batch = pending
        pending.removeAll()
        for item in batch where !item.completion.finished || item.action == "reply" {
            guard let row = rows.first(where: {
                let id = $0.text("conversation_id")
                return !id.isEmpty && (tag(id) == item.id || storage.alertID(thread: id) == item.id || item.thread == id)
            }) else { pending.append(item); continue }
            let id = row.text("conversation_id")
            let group = GroupChat.rawID(id)
            let finish = item.completion.finish
            if group == nil, core.supportsPlugins {
                guard core.appsReady else { pending.append(item); continue }
                let apps = core.linkedApps.filter { $0.peer == id }
                if core.carrierIDs.contains(id) {
                    // Raw notification IDs identify only the sending peer, never a reply target.
                    if !item.completion.finished {
                        core.alertDestination.send("")
                        core.appLaunch = apps.count == 1 ? apps[0].id : ""
                    }
                    if item.action == "reply" {
                        core.notice = "Your reply wasn’t sent. Open the conversation you want to answer and send it there. You wrote: “\(item.text)”"
                    }
                    finish()
                    clear(id)
                    continue
                }
            }
            if item.completion.finished {
                keep(item, in: id)
            } else if item.action == "read" {
                if let group {
                    let cursor: String
                    if let token = item.cursor {
                        guard let exact = storage.groupHistoryID(thread: id, cursor: token) else { finish(); continue }
                        cursor = exact
                    } else { cursor = row.text("latest_history_id") }
                    guard !cursor.isEmpty else { finish(); continue }
                    core.call("mark_group_read", ["group_id":group, "through_history_id":cursor],
                              showResultMessage:false, failure:{ _ in finish() }) { _ in finish() }
                    // A newer alert may already have replaced the one being handled.
                    if cursor != row.text("latest_history_id") { continue }
                } else {
                    core.call("open_conversation", ["conversation_id":id], failure:{ _ in finish() }) { response in
                        let sub = response.text("subscription")
                        if !sub.isEmpty { core.call("unsubscribe", ["subscription":sub]) }
                        finish()
                    }
                }
            } else {
                core.alertDestination.send(id)
                if item.action == "reply" {
                    let fields: JSON = [group == nil ? "conversation_id" : "group_id":group ?? id,
                                        "text":item.text, "client_token":item.token]
                    sending[item.token] = (item, id)
                    core.call(group == nil ? "send_message" : "send_group_message", fields,
                              failure: { [weak self] _ in self?.settle(item, sent: false) }) { [weak self] _ in
                        self?.settle(item, sent: true)
                    }
                } else { finish() }
            }
            clear(id)
        }
    }
}

struct NotificationsSettings: View {
    @ObservedObject private var wake = PushWake.shared
    @ObservedObject private var permissions = Permissions.shared
    @EnvironmentObject var core: Friends
    @AppStorage("backgroundCallRinging") private var ringing = true
    @AppStorage("messageSounds") private var sounds = true
    var body: some View {
        let options = core.settings.object("notifications")
        Form {
            if permissions.off(core) { Section { NotificationsOff().findable("Turn on notifications") } }
            Section {
                Toggle(words:"Message notifications", isOn: Binding(
                    get: { options.object("enabled").flag("value") },
                    set: { core.call("set_notifications", ["enabled": $0, "preview": false]) }
                )).disabled(options.isEmpty).findable("Message notifications")
                if options.object("action").text("action") == "allow_notifications" {
                    Button(words:"Allow notifications") { permissions.ask(.notifications) }.findable("Allow notifications")
                }
                Toggle(words:"Sound", isOn: $sounds).onChange(of: sounds) { wake.sync() }.findable("Sound")
            } footer: { Words("Notifications hide names, messages and file details.") }
            Section {
                Toggle(words:"Ring while locked", isOn: $ringing).findable("Ring while locked")
            } footer: {
                Text(!ringing ? "Calls ring only while SZ Chat is open."
                     : wake.callsRegistered && core.supportsPushWake
                     ? "Calls from friends ring even when this device is locked. Group calls may not."
                     : "Calls may not ring when SZ Chat isn’t open. Open it when you expect a call.")
            }
        }
        .leadsToRow()
        .screen("Notifications and sounds")
        .scanButton()
        .navigationBarTitleDisplayMode(.inline)
        .onChange(of: ringing) { PushWake.shared.sync() }
    }
}
