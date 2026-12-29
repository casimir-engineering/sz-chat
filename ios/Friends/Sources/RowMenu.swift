import SwiftUI

/// The menu of a row in a scrolling stack, when it is held down. The system's `contextMenu` can show and carry out the
/// menu of another row there: the one that was open before (iOS 26.5). In a List it doesn't.
struct RowMenu: ViewModifier {
    /// With the address the finger is held on.
    let menu: (MessagePlace?) -> UIMenu?
    /// Answers the message. Nil where that isn’t possible.
    var reply: (() -> Void)?
    /// What a double tap does.
    var twice: (() -> Void)?
    /// While it hangs above the others, its place in the list is empty.
    @State private var lifted = false
    /// How far it was drawn to the left.
    @State private var drawn: CGFloat = 0

    func body(content: Content) -> some View {
        content.opacity(lifted ? 0 : 1).offset(x:-drawn)
            .background(Mark(menu:menu,reply:reply,twice:twice,lift:{ lifted = $0 },draw:{ drawn = $0 }).accessibilityHidden(true))
            .overlay(alignment:.trailing) {
                if drawn > 0 {
                    let part = min(drawn / RowPlace.far,1)
                    Image(systemName:"arrowshape.turn.up.left.fill").shown().font(.footnote).foregroundStyle(.tint)
                        .frame(width:32,height:32).background(.regularMaterial,in:Circle())
                        .scaleEffect(0.4 + 0.6 * part).opacity(part).accessibilityHidden(true)
                }
            }
            .modifier(ReplyAction(reply:reply))
    }

    /// The same for those who don’t see the list.
    private struct ReplyAction: ViewModifier {
        let reply: (() -> Void)?
        func body(content: Content) -> some View {
            if let reply { content.accessibilityAction(named:Text(verbatim:"Reply"),reply) } else { content }
        }
    }

    private struct Mark: UIViewRepresentable {
        let menu: (MessagePlace?) -> UIMenu?
        let reply: (() -> Void)?
        let twice: (() -> Void)?
        let lift: (Bool) -> Void
        let draw: (CGFloat) -> Void
        func makeUIView(context: Context) -> RowPlace { RowPlace() }
        func updateUIView(_ view: RowPlace, context: Context) {
            view.menu = menu
            view.reply = reply
            view.twice = twice
            view.lift = lift
            view.draw = draw
        }
    }
}

/// Where a row is, and what can be done with it now.
final class RowPlace: UIView {
    /// From here on, letting go answers the message.
    static let far: CGFloat = 57
    var menu: (MessagePlace?) -> UIMenu? = { _ in nil }
    var reply: (() -> Void)?
    var twice: (() -> Void)?
    var lift: (Bool) -> Void = { _ in }
    var draw: (CGFloat) -> Void = { _ in }

    init() {
        super.init(frame:.zero)
        isUserInteractionEnabled = false
    }
    required init?(coder: NSCoder) { nil }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        guard window != nil else { return }
        var above = superview
        while let view = above, !(view is UIScrollView) { above = view.superview }
        if let list = above as? UIScrollView { RowMenus.of(list).rows.add(self) }
    }

    static func mark(_ places: HeldPlaces.Mark) {
        var above = places.superview
        while let view = above, !(view is UIScrollView) { above = view.superview }
        if let list = above as? UIScrollView { RowMenus.of(list).places.add(places) }
    }
}

/// Behind something in a row that is itself drawn sideways, such as the bars of a voice message.
struct KeepsSwipe: UIViewRepresentable {
    /// Taps instead: two quick ones there are meant for what is there.
    var taps = false
    func makeUIView(context: Context) -> Place { Place(taps) }
    func updateUIView(_ view: Place, context: Context) {}
    final class Place: UIView {
        private let taps: Bool
        init(_ taps: Bool) { self.taps = taps; super.init(frame:.zero) }
        required init?(coder: NSCoder) { nil }
        override func didMoveToWindow() {
            super.didMoveToWindow()
            isUserInteractionEnabled = false
            var above = superview
            while let view = above, !(view is UIScrollView) { above = view.superview }
            guard window != nil, let list = above as? UIScrollView else { return }
            if taps { RowMenus.of(list).tapped.add(self) } else { RowMenus.of(list).kept.add(self) }
        }
    }
}

extension View {
    /// For whatever does something of its own when it is tapped.
    func keepsTaps() -> some View { background { KeepsSwipe(taps:true).accessibilityHidden(true) } }
}

/// When a link in the words of a message was last tapped: the second tap is not for the message.
@MainActor enum RowTouch { static var last = Date.distantPast }

/// A finger that goes to the left. It gives way at once to one that scrolls, as in Telegram.
private final class ReplyPan: UIPanGestureRecognizer {
    var begins: (CGPoint) -> Bool = { _ in false }
    private var first = CGPoint.zero
    private var valid = false

    override func reset() {
        super.reset()
        valid = false
    }
    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        super.touchesBegan(touches,with:event)
        first = touches.first?.location(in:view) ?? .zero
        if !begins(first) { state = .failed }
    }
    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent) {
        if !valid, let now = touches.first?.location(in:view) {
            let x = now.x - first.x, y = abs(now.y - first.y)
            if x > 2 || y > 2 && y * 1.7 > -x { state = .failed; return }
            if x < -4 { valid = true }
        }
        if valid { super.touchesMoved(touches,with:event) }
    }
}

/// One for all rows of a list. It asks the row under the finger at that very moment.
private final class RowMenus: NSObject, UIContextMenuInteractionDelegate, UIGestureRecognizerDelegate {
    private static var key = 0
    let rows = NSHashTable<RowPlace>.weakObjects()
    /// Where a finger that goes sideways does something else.
    let kept = NSHashTable<UIView>.weakObjects()
    /// Where taps do.
    let tapped = NSHashTable<UIView>.weakObjects()
    /// The addresses in the words.
    let places = NSHashTable<HeldPlaces.Mark>.weakObjects()
    private weak var list: UIScrollView?
    private weak var open: RowPlace?

    static func of(_ list: UIScrollView) -> RowMenus {
        if let known = objc_getAssociatedObject(list,&key) as? RowMenus { return known }
        let menus = RowMenus()
        menus.list = list
        objc_setAssociatedObject(list,&key,menus,.OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        list.addInteraction(UIContextMenuInteraction(delegate:menus))
        let pan = ReplyPan(target:menus,action:#selector(pan(_:)))
        pan.maximumNumberOfTouches = 1
        pan.delegate = menus
        pan.begins = { [weak menus] at in
            guard let menus, !menus.covers(menus.kept,at) else { return false }
            return menus.row(at:at) { $0.reply != nil } != nil
        }
        list.addGestureRecognizer(pan)
        list.panGestureRecognizer.require(toFail:pan)
        let twice = UITapGestureRecognizer(target:menus,action:#selector(twice(_:)))
        twice.numberOfTapsRequired = 2
        twice.delaysTouchesEnded = false
        twice.cancelsTouchesInView = false
        list.addGestureRecognizer(twice)
        return menus
    }

    /// The one there that can do it: a photo of an album has a menu of its own, but the album is drawn aside as a whole.
    private func row(at location: CGPoint, _ can: (RowPlace) -> Bool) -> RowPlace? {
        guard let list else { return nil }
        return rows.allObjects.first { $0.window != nil && $0.bounds.insetBy(dx:0,dy:-1).contains($0.convert(location,from:list)) && can($0) }
    }

    private func covers(_ marks: NSHashTable<UIView>, _ at: CGPoint) -> Bool {
        guard let list else { return false }
        return marks.allObjects.contains { $0.window != nil && $0.bounds.contains($0.convert(at,from:list)) }
    }

    private weak var answered: RowPlace?
    private var reached = false
    private let tick = UIImpactFeedbackGenerator(style:.light)

    @objc private func pan(_ pan: UIPanGestureRecognizer) {
        guard let list else { return }
        let way = max(0,-pan.translation(in:list).x)
        switch pan.state {
        case .began:
            let start = pan.location(in:list), moved = pan.translation(in:list)
            answered = row(at:CGPoint(x:start.x - moved.x,y:start.y - moved.y)) { $0.reply != nil }
            reached = false
            tick.prepare()
            fallthrough
        case .changed:
            if way >= RowPlace.far, !reached { tick.impactOccurred() }
            reached = way >= RowPlace.far
            // Beyond that it only gives a little.
            answered?.draw(way <= RowPlace.far ? way : RowPlace.far + min((way - RowPlace.far) * 0.25,24))
        case .ended, .cancelled, .failed:
            let row = answered
            answered = nil
            withAnimation(.spring(response:0.3,dampingFraction:0.85)) { row?.draw(0) }
            if pan.state == .ended && reached { row?.reply?() }
        default: break
        }
    }

    @objc private func twice(_ tap: UITapGestureRecognizer) {
        guard let list, Date().timeIntervalSince(RowTouch.last) > 0.7, !covers(tapped,tap.location(in:list)), let act = row(at:tap.location(in:list),{ $0.twice != nil })?.twice else { return }
        tick.impactOccurred()
        act()
    }

    func contextMenuInteraction(_ interaction: UIContextMenuInteraction, configurationForMenuAtLocation location: CGPoint) -> UIContextMenuConfiguration? {
        var menu: UIMenu?
        let place = list.flatMap { list in places.allObjects.lazy.filter { $0.window != nil }.compactMap { $0.place(at:$0.convert(location,from:list)) }.first }
        guard let row = row(at:location,{ menu = $0.menu(place); return menu != nil }), let menu else { return nil }
        open = row
        return UIContextMenuConfiguration(identifier:nil,previewProvider:nil) { _ in menu }
    }

    private func preview() -> UITargetedPreview? {
        guard let list, let row = open, row.window != nil else { return nil }
        // Of a long message, what is on screen.
        let frame = row.convert(row.bounds,to:list).intersection(list.bounds)
        guard frame.height > 1, let picture = list.resizableSnapshotView(from:frame,afterScreenUpdates:false,withCapInsets:.zero) else { return nil }
        let look = UIPreviewParameters()
        look.backgroundColor = .clear
        look.shadowPath = UIBezierPath()
        return UITargetedPreview(view:picture,parameters:look,target:UIPreviewTarget(container:list,center:CGPoint(x:frame.midX,y:frame.midY)))
    }

    func contextMenuInteraction(_ interaction: UIContextMenuInteraction, configuration: UIContextMenuConfiguration,
                                highlightPreviewForItemWithIdentifier identifier: any NSCopying) -> UITargetedPreview? { preview() }

    func contextMenuInteraction(_ interaction: UIContextMenuInteraction, willDisplayMenuFor configuration: UIContextMenuConfiguration,
                                animator: (any UIContextMenuInteractionAnimating)?) { open?.lift(true) }

    func contextMenuInteraction(_ interaction: UIContextMenuInteraction, willEndFor configuration: UIContextMenuConfiguration,
                                animator: (any UIContextMenuInteractionAnimating)?) {
        let row = open
        if let animator { animator.addCompletion { row?.lift(false) } } else { row?.lift(false) }
    }
}
