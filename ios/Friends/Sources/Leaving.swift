import Combine
import UIKit
import UserNotifications

/// iOS stops an app moments after the person leaves it. Until then what they just sent goes out, and the connections
/// are let go: whoever writes next would otherwise talk to a phone that stands still, and no push would come.
/// Everything runs on the main queue.
final class Leaving {
    static let shared = Leaving()
    private var task = UIBackgroundTaskIdentifier.invalid
    private var turn = 0
    /// What the library is asked with goes at the earliest then.
    private var restsAt: TimeInterval = 0
    private var until: TimeInterval = 0
    /// The library let its connections go and the app may have stood still since.
    private var rested = false
    private var core: Friends { Friends.shared }
    private static let settles: TimeInterval = 8, longest: TimeInterval = 25

    /// Called once, while the app launches.
    func install() {
        let center = NotificationCenter.default
        center.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { [weak self] _ in
            // Whoever comes right back finds everything as it was.
            self?.left(after: Self.settles)
        }
        center.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main) { [weak self] _ in self?.returned() }
    }

    /// The app is in the background, or has done there what it was woken for.
    func left(after wait: TimeInterval = 0) {
        guard UIApplication.shared.applicationState == .background else { return }
        let now = ProcessInfo.processInfo.systemUptime
        if task != .invalid {
            until = now + Self.longest
            return
        }
        task = UIApplication.shared.beginBackgroundTask(withName: "Finish sending") { [weak self] in self?.end() }
        guard task != .invalid else { return }
        DirectCalls.shared.leaving = true
        restsAt = now + wait
        until = now + Self.longest
        turn += 1
        look(turn)
    }

    private func again(_ mine: Int, _ wait: TimeInterval) {
        DispatchQueue.main.asyncAfter(deadline: .now() + wait) { [weak self] in self?.look(mine) }
    }

    private func look(_ mine: Int) {
        guard mine == turn, task != .invalid else { return }
        let now = ProcessInfo.processInfo.systemUptime
        // A call keeps the app running by itself. What comes after it starts anew.
        if !DirectCalls.shared.idleForRelay || PushWake.shared.fetching {
            until = now + Self.longest
            return again(mine, 1)
        }
        guard now < until else { return end() }
        guard core.ready else { return again(mine, 1) }
        guard core.offered.contains("push.rest.v1") else { return end() }
        let asks = now >= restsAt
        // Something may wait for a friend who isn’t there. The connections go all the same before iOS stops the app.
        // After a push less time is left than after leaving.
        let left = min(until - now, UIApplication.shared.backgroundTimeRemaining - 3)
        core.call("push_rest", ["rest": asks || left < 4, "ends": left < 4], showResultMessage: false, failure: { [weak self] _ in self?.again(mine, 1) }) { [weak self] result in
            guard let self, mine == self.turn else { return }
            guard result.flag("rests") else { return self.again(mine, 1) }
            self.rested = true
            // The goodbye has to leave this phone.
            DispatchQueue.main.asyncAfter(deadline: .now() + 1) { if mine == self.turn { self.end() } }
        }
    }

    private func end() {
        guard task != .invalid else { return }
        let old = task
        task = .invalid
        turn += 1
        DirectCalls.shared.leaving = false
        UIApplication.shared.endBackgroundTask(old)
    }

    private func returned() {
        end()
        guard rested else { return }
        rested = false
        // The connection from before is dead by now, and nothing says so: the library makes a new one at once.
        core.call("push_refresh", ["event": UUID().uuidString.lowercased()], showResultMessage: false, failure: { _ in }, done: nil)
    }
}

/// The number on the app’s icon, the same as at Chats.
final class IconNumber {
    static let shared = IconNumber()
    private var shown: Int?
    private var watching: AnyCancellable?

    /// Called once, while the app launches.
    func install() {
        let core = Friends.shared
        watching = core.objectWillChange.debounce(for: .milliseconds(400), scheduler: DispatchQueue.main).sink { [weak self] _ in self?.update() }
    }

    private func update() {
        let core = Friends.shared
        // While the library starts, nothing is known yet. While the phone is locked, neither are the archived chats and
        // those marked as unread. The number stays.
        guard core.ready, core.chatsReady, core.pushAccount != nil, core.vault != nil else { return }
        let count = core.unreadNumber
        guard count != shown else { return }
        shown = count
        UNUserNotificationCenter.current().setBadgeCount(count) { _ in }
    }
}
