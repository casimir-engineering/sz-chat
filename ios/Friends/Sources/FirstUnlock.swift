import Combine
import UIKit

/// After the iPhone was restarted, nothing of this app can be read until it was unlocked once: neither the chats nor the
/// keys. A push can start the app before that. Main thread only.
enum FirstUnlock {
    private static var seen = false
    private static var waiting = [() -> Void]()
    private static var signs = [AnyCancellable]()

    /// The iPhone was unlocked since its start, or there is nothing here yet that would need it.
    static var over: Bool {
        if seen { return true }
        guard let folder = try? FileManager.default.url(for:.applicationSupportDirectory,in:.userDomainMask,appropriateFor:nil,create:false) else { return true }
        let file = open(folder.appendingPathComponent("Friends/friends.sqlite").path,O_RDONLY)
        if file < 0 && (errno == EPERM || errno == EACCES) { return false }
        if file >= 0 { close(file) }
        seen = true
        return true
    }

    /// At once where nothing is in the way, else as soon as the iPhone is unlocked.
    static func then(_ work: @escaping () -> Void) {
        guard !over else { work(); return }
        waiting.append(work)
        guard signs.isEmpty else { return }
        for name in [UIApplication.protectedDataDidBecomeAvailableNotification,UIApplication.willEnterForegroundNotification,
                     UIApplication.didBecomeActiveNotification] {
            NotificationCenter.default.publisher(for:name).sink { _ in look() }.store(in:&signs)
        }
        // Those can come a moment too early.
        Timer.publish(every:1,on:.main,in:.common).autoconnect().sink { _ in look() }.store(in:&signs)
    }

    /// Also called with every push: an app that stood still while the iPhone was unlocked may get it before those signs.
    static func look() {
        guard !waiting.isEmpty, over else { return }
        let works = waiting
        waiting = []
        signs = []
        works.forEach { $0() }
    }
}
