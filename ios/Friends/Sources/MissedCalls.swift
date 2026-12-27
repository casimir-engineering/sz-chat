import UserNotifications

/// The notice that a call rang here and nobody took it. A call that never reached this phone is told by the library.
enum MissedCalls {
    private static func identifier(_ id: String) -> String { "missed-call-" + id }

    static func tell(_ call: PastCall) {
        let core = Friends.shared
        guard core.settings.object("notifications").object("enabled").flag("value") else { return }
        let content = UNMutableNotificationContent()
        // Like the notices of messages it names nobody.
        content.title = "SZ Chat"
        content.body = call.group ? "Missed group call" : "Missed call"
        if let chat = NoticeNames.name(call.chat, account: core.folderAccount) { content.userInfo = ["chat": chat] }
        // It rang a moment ago, so the notice makes no sound.
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier:identifier(call.id),content:content,trigger:nil))
    }

    /// The chat a tap on the notice leads to, by the name its own notices have. Nil for any other notice.
    static func chat(_ request: UNNotificationRequest) -> String? {
        request.identifier.hasPrefix(identifier("")) ? request.content.userInfo["chat"] as? String : nil
    }

    static func looked(at chat: String) { CallHistory.shared.looked(at:chat) }

    static func withdraw(_ calls: [String]) {
        guard !calls.isEmpty else { return }
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers:calls.map(identifier))
    }
}
