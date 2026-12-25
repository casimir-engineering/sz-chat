import UserNotifications

/// The notice that a call rang here and nobody took it. A call that never reached this phone is told by the library.
enum MissedCalls {
    private static func identifier(_ id: String) -> String { "missed-call-" + id }

    /// Off until a tap on the notice opens its chat.
    private static let on = false

    static func tell(_ call: PastCall) {
        guard on else { return }
        let core = Friends.shared
        let row = (core.groupRows + core.list.rows("rows")).first { $0.text("conversation_id") == call.chat }
        let name = row?.text("title").nonempty ?? call.name.nonempty ?? "SZ Chat"
        let chat = core.vault?.alertID(thread:call.chat)
        let words = call.group ? "Missed group call" : "Missed call"
        PlainNotice.content(chat:call.chat,name:name,words:words,hidden:words) { content in
            // It rang a moment ago, so the notice makes no sound.
            content.sound = nil
            if let chat { content.userInfo["chat"] = chat }
            // Another device may have answered while the picture was loading.
            guard CallHistory.shared.isMissed(call.id) else { return }
            UNUserNotificationCenter.current().add(UNNotificationRequest(identifier:identifier(call.id),content:content,trigger:nil))
        }
    }

    static func withdraw(_ calls: [String]) {
        guard !calls.isEmpty else { return }
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers:calls.map(identifier))
    }
}

/// Stands in for `Announcement.content` (G11, G12), with the same signature. Like the notices of messages it names nobody.
private enum PlainNotice {
    static func content(chat: String, name: String, words: String, hidden: String, then: @escaping (UNMutableNotificationContent) -> Void) {
        let content = UNMutableNotificationContent()
        content.title = "SZ Chat"
        content.body = hidden
        if let thread = Friends.shared.vault?.alertID(thread:chat) { content.threadIdentifier = thread }
        DispatchQueue.main.async { then(content) }
    }
}
