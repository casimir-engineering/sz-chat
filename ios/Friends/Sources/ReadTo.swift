import UIKit

/// Tells how far the chat with a friend was read: up to the newest message on screen once the list is at rest.
@MainActor final class ReadTo {
    /// Off until all apps do it alike. Then the library isn't told of it and nothing of it is used, whatever the library offers.
    nonisolated static let on = false

    /// The chat that is in front, or nil while something else is.
    var chat: String? {
        didSet {
            guard chat != oldValue else { return }
            last = ""
            told = []
            wait()
        }
    }
    var moving = false
    private var visible = Set<String>()
    private var last = ""
    /// What was on screen whenever it was told. A message can still arrive above the newest.
    private var told = Set<String>()
    private var waiting: Task<Void,Never>?

    /// At least half of it can be seen, or it fills half of the screen.
    static func shows(_ row: CGRect, in height: CGFloat) -> Bool {
        let part = min(row.maxY,height) - max(row.minY,0)
        return part > 0 && part >= min(row.height,height) / 2
    }

    func place(_ item: String, _ on: Bool) {
        if on { visible.insert(item) } else { visible.remove(item) }
        wait()
    }

    private func wait() {
        waiting?.cancel()
        guard chat != nil else { waiting = nil; return }
        waiting = Task { [weak self] in
            var pause = 350
            while true {
                do { try await Task.sleep(for:.milliseconds(pause)) } catch { return }
                guard let self, let chat = self.chat else { return }
                if self.moving { pause = 350 } else if Self.covered { pause = 1000 } else { self.tell(chat); return }
            }
        }
    }

    private static var covered: Bool {
        UIApplication.shared.connectedScenes.contains { scene in
            (scene as? UIWindowScene)?.windows.contains {
                // A sheet or a question, or a call that takes the whole screen.
                !$0.isHidden && ($0.rootViewController?.presentedViewController != nil || $0 is CallWindow && $0.accessibilityViewIsModal)
            } ?? false
        }
    }

    private func tell(_ chat: String) {
        let items = Friends.shared.visibleChat(chat).rows("items").filter {
            ["message","transfer"].contains($0.text("kind")) && visible.contains($0.text("item_id"))
        }.map { $0.text("item_id") }
        guard let newest = items.last, newest != last || !told.isSuperset(of:items) else { return }
        last = newest
        told.formUnion(items)
        send(items,chat)
    }

    private func send(_ items: [String], _ chat: String) {
        guard let newest = items.last else { return }
        Friends.shared.call("seen",["conversation_id":chat,"item_id":newest],showResultMessage:false,failure:{ [weak self] reply in
            // One that isn’t in the chat any more: up to the one above it.
            if reply.text("code") == "not_found", self?.chat == chat { self?.send(items.dropLast(),chat) }
        },done:nil)
    }
}
