import SwiftUI

/// The menu of a row in a scrolling stack, when it is held down. The system's `contextMenu` can show and carry out the
/// menu of another row there: the one that was open before (iOS 26.5). In a List it doesn't.
struct RowMenu: ViewModifier {
    let menu: () -> UIMenu?
    /// While it hangs above the others, its place in the list is empty.
    @State private var lifted = false

    func body(content: Content) -> some View {
        content.opacity(lifted ? 0 : 1).background(Mark(menu:menu,lift:{ lifted = $0 }).accessibilityHidden(true))
    }

    private struct Mark: UIViewRepresentable {
        let menu: () -> UIMenu?
        let lift: (Bool) -> Void
        func makeUIView(context: Context) -> RowPlace { RowPlace() }
        func updateUIView(_ view: RowPlace, context: Context) {
            view.menu = menu
            view.lift = lift
        }
    }
}

/// Where a row is, and the menu it has now.
final class RowPlace: UIView {
    var menu: () -> UIMenu? = { nil }
    var lift: (Bool) -> Void = { _ in }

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
}

/// One for all rows of a list. It asks the row under the finger at that very moment.
private final class RowMenus: NSObject, UIContextMenuInteractionDelegate {
    private static var key = 0
    let rows = NSHashTable<RowPlace>.weakObjects()
    private weak var list: UIScrollView?
    private weak var open: RowPlace?

    static func of(_ list: UIScrollView) -> RowMenus {
        if let known = objc_getAssociatedObject(list,&key) as? RowMenus { return known }
        let menus = RowMenus()
        menus.list = list
        objc_setAssociatedObject(list,&key,menus,.OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        list.addInteraction(UIContextMenuInteraction(delegate:menus))
        return menus
    }

    func contextMenuInteraction(_ interaction: UIContextMenuInteraction, configurationForMenuAtLocation location: CGPoint) -> UIContextMenuConfiguration? {
        guard let list, let row = rows.allObjects.first(where:{ $0.window != nil && $0.bounds.insetBy(dx:0,dy:-3).contains($0.convert(location,from:list)) }),
              let menu = row.menu() else { return nil }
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
