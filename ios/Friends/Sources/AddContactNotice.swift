import UserNotifications

/// Somebody in a linked app accepted a request, and there is no chat with them yet. A tap leads to the app’s contacts.
extension PrivateNotifications {
    /// Such a notification names no chat, only the request: `request:<app>:<id>`.
    static func withoutChat(_ post: Post) -> Bool {
        post.kind == "request" && (post.conversation_id ?? "").isEmpty && post.thread.split(separator: ":").count > 2
    }

    static func mark(_ content: UNMutableNotificationContent, _ post: Post) {
        guard withoutChat(post) else { return }
        content.userInfo["contacts"] = post.thread.split(separator: ":").dropFirst().dropLast().joined(separator: ":")
    }

    /// Whether the tapped notification was such a one.
    func opensAccepted(_ response: UNNotificationResponse, completion: @escaping () -> Void) -> Bool {
        guard let app = response.notification.request.content.userInfo["contacts"] as? String else { return false }
        Task { @MainActor in
            let core = Friends.shared
            for _ in 0..<60 where !(core.ready && core.chatsReady && core.appsReady) { try? await Task.sleep(for: .milliseconds(250)) }
            // It may be of another profile, or of an app that was taken away since.
            if core.linkedApps.contains(where: { $0.id == app }) { MainTabs.shared.showContacts(of: app) }
            else { core.alertDestination.send("") }
            completion()
        }
        return true
    }
}
