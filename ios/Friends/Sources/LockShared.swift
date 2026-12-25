import Foundation

/// What the notifications need to know of the app lock, in the store the app shares with them. Nothing else goes in here.
enum LockShared {
    static let group = "group.app.shenzhen.messenger.notifications"
    private static let key = "appLock"

    /// Nil when it can’t be read or was never written. Then nothing says who wrote or what.
    static var stored: Bool? { UserDefaults(suiteName:group)?.object(forKey:key) as? Bool }

    static func set(_ on: Bool) { UserDefaults(suiteName:group)?.set(on,forKey:key) }
}
