import SwiftUI
import UIKit

/// Swiping the lists sideways, from one app’s tab to the next. As in Telegram it begins away from the edges:
/// a swipe that begins at an edge is the row’s own.
struct TabSwipe: UIViewRepresentable {
    /// Whether there is a list on this side: 1 is the next one, -1 the one before.
    let leads: (Int) -> Bool
    let began: (Int, CGFloat) -> Void
    let moved: (CGFloat) -> Void
    /// Whether the other list stays.
    let ended: (Bool) -> Void

    func makeUIView(context: Context) -> Area { Area() }
    func updateUIView(_ view: Area, context: Context) { view.swipe = self }
    static func dismantleUIView(_ view: Area, coordinator: ()) { view.detach() }

    final class Area: UIView, UIGestureRecognizerDelegate {
        var swipe: TabSwipe?
        private lazy var pan: UIPanGestureRecognizer = {
            let pan = UIPanGestureRecognizer(target:self,action:#selector(panned))
            pan.delegate = self
            pan.maximumNumberOfTouches = 1
            return pan
        }()
        private var side = 0

        override init(frame: CGRect) {
            super.init(frame:frame)
            isUserInteractionEnabled = false
        }
        required init?(coder: NSCoder) { nil }

        func detach() { pan.view?.removeGestureRecognizer(pan) }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            detach()
            guard window != nil else { return }
            // The lists are built after this view.
            DispatchQueue.main.async { [weak self] in
                guard let self, window != nil else { return }
                var view = superview
                while let one = view, !Self.holdsList(one) { view = one.superview }
                view?.addGestureRecognizer(pan)
            }
        }

        private static func holdsList(_ view: UIView) -> Bool { view is UICollectionView || view.subviews.contains(where:holdsList) }

        func gestureRecognizer(_ recognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
            let at = touch.location(in:self)
            let edge = min(max(bounds.width / 6,22),80)
            return bounds.contains(at) && at.x > edge && at.x < bounds.width - edge
        }

        override func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
            guard recognizer === pan else { return super.gestureRecognizerShouldBegin(recognizer) }
            let speed = pan.velocity(in:self)
            guard abs(speed.x) > abs(speed.y) * 1.5 else { return false }
            side = speed.x < 0 ? 1 : -1
            return swipe?.leads(side) == true
        }

        func gestureRecognizer(_ recognizer: UIGestureRecognizer, shouldBeRequiredToFailBy other: UIGestureRecognizer) -> Bool {
            other is UIPanGestureRecognizer
        }

        @objc private func panned() {
            let width = max(bounds.width,1)
            // Not past the other list, nor to the other side.
            let moved = min(max(pan.translation(in:self).x * CGFloat(-side),0),width)
            switch pan.state {
            case .began: swipe?.began(side,width)
            case .changed: swipe?.moved(moved * CGFloat(-side))
            case .ended:
                let speed = pan.velocity(in:self).x * CGFloat(-side)
                swipe?.ended(speed > 300 || speed > -300 && moved > width / 2)
            case .cancelled, .failed: swipe?.ended(false)
            default: break
            }
        }
    }
}
