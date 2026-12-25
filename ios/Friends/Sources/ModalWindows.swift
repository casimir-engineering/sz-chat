import UIKit

/// A page over the whole app, such as a call.
class CoverWindow: UIWindow {
    var covers = true {
        didSet { if covers != oldValue { windowScene?.quietBelow() } }
    }
    private weak var before: UIWindow?

    /// Of several windows VoiceOver reads the key window and the topmost one. That is the button for feedback, so this one has to be key.
    func takeKey() {
        guard !isKeyWindow else { return }
        let now = windowScene?.keyWindow
        // Somebody may be writing in what is open above this one. It gives the key here when it closes.
        if let now, now.windowLevel > windowLevel, now.showsSheet { return }
        before = now
        makeKey()
    }

    /// Back to the one that had it, or to a page that has covered the app since.
    func giveKey() {
        guard isKeyWindow else { return }
        windowScene?.giveKey(from:self,to:before)
    }
}

private extension UIWindow {
    var showsSheet: Bool { rootViewController?.presentedViewController != nil }
}

extension UIWindowScene {
    /// `before` had it, and gets it back if it is the app or has something open. The window of the button for feedback is always there.
    func giveKey(from old: UIWindow, to before: UIWindow? = nil) {
        let shown = windows.filter { !$0.isHidden && $0 !== old }
        let cover = shown.compactMap { $0 as? CoverWindow }.filter(\.covers).max { $0.windowLevel < $1.windowLevel }
        let next = cover ?? shown.first { $0 === before && ($0.windowLevel == .normal || $0.showsSheet) }
            ?? shown.first { $0.windowLevel == .normal && $0.rootViewController != nil }
        next?.makeKey()
    }

    /// VoiceOver reads nothing of what lies below a page that covers the app; accessibilityViewIsModal on its window doesn’t do that.
    /// What lies above, as the button for feedback, stays.
    func quietBelow() {
        let top = windows.compactMap { $0 as? CoverWindow }.filter { !$0.isHidden && $0.covers }.max { $0.windowLevel < $1.windowLevel }
        var changed = false
        for window in windows {
            let below = top.map { window !== $0 && window.windowLevel < $0.windowLevel } ?? false
            if window.accessibilityElementsHidden != below { window.accessibilityElementsHidden = below; changed = true }
        }
        if changed { UIAccessibility.post(notification:.screenChanged,argument:nil) }
    }
}
