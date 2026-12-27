import SwiftUI
import UIKit

/// How tall the keyboard was, so that the stickers take its place without the page jumping.
private enum KeyboardSpace {
    private static var known: CGFloat = 0

    static func learn(_ note: Notification) {
        guard let frame = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect,
              let window = UIApplication.shared.connectedScenes.compactMap({ ($0 as? UIWindowScene)?.keyWindow }).first else { return }
        let height = window.bounds.intersection(window.convert(frame,from:nil)).height - window.safeAreaInsets.bottom
        // Only a bar shows with a keyboard of its own.
        if height > 180 { known = height }
    }

    /// Below the writing field, down to the edge of the screen.
    static var foot: CGFloat {
        (UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first?.safeAreaInsets.bottom ?? 0) + 8
    }

    static var height: CGFloat {
        let screen = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first?.bounds.height ?? 700
        return min(known > 0 ? known : 290,screen * 0.45)
    }
}

/// A sticker: a square with one corner lifted, and a face. The system has no sign for it.
struct StickerSign: View {
    var body: some View {
        ZStack {
            Fold().stroke(style:StrokeStyle(lineWidth:1.7,lineCap:.round,lineJoin:.round))
            Face().stroke(style:StrokeStyle(lineWidth:1.7,lineCap:.round))
        }.frame(width:20,height:20)
    }

    private struct Fold: Shape {
        func path(in r: CGRect) -> Path {
            let c = r.width * 0.27, f = r.width * 0.4
            var p = Path()
            p.move(to:CGPoint(x:r.maxX,y:r.maxY - f))
            p.addLine(to:CGPoint(x:r.maxX,y:r.minY + c))
            p.addArc(tangent1End:CGPoint(x:r.maxX,y:r.minY),tangent2End:CGPoint(x:r.minX,y:r.minY),radius:c)
            p.addArc(tangent1End:CGPoint(x:r.minX,y:r.minY),tangent2End:CGPoint(x:r.minX,y:r.maxY),radius:c)
            p.addArc(tangent1End:CGPoint(x:r.minX,y:r.maxY),tangent2End:CGPoint(x:r.maxX,y:r.maxY),radius:c)
            p.addLine(to:CGPoint(x:r.maxX - f,y:r.maxY))
            p.closeSubpath()
            p.move(to:CGPoint(x:r.maxX,y:r.maxY - f))
            p.addArc(tangent1End:CGPoint(x:r.maxX - f,y:r.maxY - f),tangent2End:CGPoint(x:r.maxX - f,y:r.maxY),radius:c * 0.8)
            p.addLine(to:CGPoint(x:r.maxX - f,y:r.maxY))
            return p
        }
    }

    private struct Face: Shape {
        func path(in r: CGRect) -> Path {
            var p = Path()
            for x in [0.33,0.63] {
                p.move(to:CGPoint(x:r.width * x,y:r.height * 0.3))
                p.addLine(to:CGPoint(x:r.width * x,y:r.height * 0.36))
            }
            p.move(to:CGPoint(x:r.width * 0.26,y:r.height * 0.54))
            p.addQuadCurve(to:CGPoint(x:r.width * 0.56,y:r.height * 0.62),control:CGPoint(x:r.width * 0.36,y:r.height * 0.74))
            return p
        }
    }
}

/// In the writing field: the stickers, or back to the keyboard.
struct StickerButton: View {
    let open: Bool
    let action: () -> Void
    var body: some View {
        Button(action:action) {
            Group { if open { Image(systemName:"keyboard").font(.system(size:19)) } else { StickerSign() } }
                .shown().foregroundStyle(.secondary).frame(width:44,height:39).contentShape(Rectangle())
        }.buttonStyle(.plain).accessibilityLabel(open ? "Keyboard" : "Stickers")
    }
}

/// The person's stickers where the keyboard was.
struct StickerPanel: View {
    let send: (OwnSticker) -> Void
    let close: () -> Void
    @ObservedObject private var stickers = Stickers.shared
    @State private var moving = false
    /// They stay in their places while the panel is open: two quick taps are meant for the same sticker.
    @State private var before: [String]?
    @State private var height = KeyboardSpace.height
    /// The stickers go on under the edge at the bottom.
    @State private var foot = KeyboardSpace.foot
    @State private var panel = UUID()
    @State private var sight = [String]()
    /// One in sight has been empty for a while.
    @State private var late = false
    @State private var photos = false
    @State private var files = false
    @ObservedObject private var core = Friends.shared
    @Environment(\.scenePhase) private var phase

    private var missing: Bool { !sight.isEmpty && stickers.all.contains { $0.path == nil && sight.contains($0.id) } }

    private var recent: [OwnSticker] {
        moving ? [] : (before ?? []).compactMap { id in stickers.all.first { $0.id == id } }
    }

    var body: some View {
        VStack(spacing:0) {
            HStack {
                if moving { Words("Hold a sticker, then drag it.").font(.subheadline).foregroundStyle(.secondary) }
                Spacer()
                if moving { Button(words:"Done") { moving = false }.bold().frame(minHeight:44) }
                else {
                    Button(action:close) { Image(systemName:"chevron.down").shown().frame(width:44,height:36).contentShape(Rectangle()) }
                        .buttonStyle(.plain).foregroundStyle(.secondary).accessibilityLabel("Close stickers")
                }
            }.padding(.horizontal,8)
            if stickers.loaded && stickers.all.isEmpty {
                ScrollView {
                    VStack(spacing:10) {
                        if core.makesStickers { NewStickerButton(photos:{ photos = true },files:{ files = true }).frame(width:84,height:84) }
                        Group {
                            if core.makesStickers { Words("Make stickers from your photos and GIFs, or hold a picture in a chat and choose “Add to stickers”. You’ll have them here on all your devices.") }
                            else { Words("Hold a sticker in a chat and choose “Add to stickers”. You’ll have it here on all your devices.") }
                        }.foregroundStyle(.secondary).multilineTextAlignment(.center).padding(.horizontal,32)
                    }.frame(maxWidth:.infinity).padding(.vertical,8)
                }.scrollBounceBehavior(.basedOnSize).defaultScrollAnchor(.center)
            } else if stickers.failed && !stickers.loaded {
                VStack(spacing:8) {
                    Words("Couldn’t load your stickers.").foregroundStyle(.secondary)
                    Button(words:"Try again") { stickers.load() }.frame(minHeight:44)
                }.frame(maxWidth:.infinity,maxHeight:.infinity)
            } else {
                if late && missing {
                    Words("Missing stickers appear when another of your devices is online.")
                        .font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
                        .fixedSize(horizontal:false,vertical:true).padding(.horizontal,16).padding(.bottom,8)
                }
                StickerGrid(recent:recent,all:stickers.all,moving:moving,makes:core.makesStickers && !moving,
                            photos:{ photos = true },files:{ files = true },send:send,remove:{ stickers.remove($0) },
                            move:{ moving = true },place:{ stickers.move($0,to:$1) },
                            see:{ ids in
                                sight = ids
                                if phase != .background { stickers.shows(ids,in:panel) }
                            },foot:foot).padding(.bottom,-foot)
            }
        }
        .frame(height:height)
        .modifier(StickerSources(photos:$photos,files:$files))
        .onAppear {
            height = KeyboardSpace.height
            foot = KeyboardSpace.foot
            if !stickers.loaded { stickers.load() }
        }
        .onDisappear { stickers.hides(panel) }
        .onChange(of:phase) { _,now in
            if now == .background { stickers.hides(panel) } else if now == .active { stickers.shows(sight,in:panel) }
        }
        .task(id:missing) {
            late = false
            guard missing else { return }
            try? await Task.sleep(for:.seconds(10))
            if !Task.isCancelled { late = true }
        }
        .onChange(of:stickers.loaded,initial:true) { _,loaded in if loaded && before == nil { before = stickers.recent } }
        .onChange(of:stickers.all.isEmpty) { _,none in if none { moving = false } }
    }
}

/// Learns the height even while the panel is closed.
struct LearnsKeyboard: ViewModifier {
    func body(content: Content) -> some View {
        content.onReceive(NotificationCenter.default.publisher(for:UIResponder.keyboardWillShowNotification)) { KeyboardSpace.learn($0) }
    }
}

private struct StickerCell: View {
    let sticker: OwnSticker
    let moving: Bool
    @State private var image: UIImage?

    private static let small: NSCache<NSString,UIImage> = {
        let cache = NSCache<NSString,UIImage>()
        cache.totalCostLimit = 24 * 1024 * 1024
        return cache
    }()

    var body: some View {
        ZStack {
            if let image = image ?? sticker.path.flatMap({ Self.small.object(forKey:$0 as NSString) }) {
                Image(uiImage:image).resizable().scaledToFit()
            } else {
                RoundedRectangle(cornerRadius:11).fill(Color.secondary.opacity(0.14))
                    .aspectRatio(sticker.width > 0 && sticker.height > 0 ? min(4,max(0.25,CGFloat(sticker.width) / CGFloat(sticker.height))) : 1,contentMode:.fit)
            }
        }
        .padding(4)
        .frame(maxWidth:.infinity,maxHeight:.infinity)
        .background { if moving { RoundedRectangle(cornerRadius:12).fill(Color.secondary.opacity(0.12)) } }
        .modifier(FeedbackCover())
        .task(id:sticker.path) {
            guard let path = sticker.path else { image = nil; return }
            if let known = Self.small.object(forKey:path as NSString) { image = known; return }
            let read = await Task.detached(priority:.userInitiated) { StickerFilm(path)?.picture(0,side:240) }.value
            guard !Task.isCancelled, let read else { return }
            Self.small.setObject(read,forKey:path as NSString,cost:Int(read.size.width * read.size.height * 4))
            image = read
        }
    }
}

/// UIKit's own grid: it scrolls along while a sticker is dragged, and its menu is always that of the one held down.
private struct StickerGrid: UIViewRepresentable {
    enum Part: Hashable { case recent, own }
    struct Place: Hashable { let part: Part; let id: String }
    /// The first place of all, which is no sticker.
    static let new = ""

    let recent: [OwnSticker]
    var all: [OwnSticker]
    let moving: Bool
    /// New ones can be made.
    let makes: Bool
    let photos: () -> Void
    let files: () -> Void
    let send: (OwnSticker) -> Void
    let remove: (String) -> Void
    let move: () -> Void
    let place: (String,Int) -> Void
    /// Which ones can be seen, once the grid rests.
    let see: ([String]) -> Void
    let foot: CGFloat

    func makeCoordinator() -> Keeper { Keeper(self) }

    func makeUIView(context: Context) -> UICollectionView {
        let layout = UICollectionViewCompositionalLayout { _,space in
            let columns = max(4,Int(space.container.effectiveContentSize.width / 84))
            let item = NSCollectionLayoutItem(layoutSize:NSCollectionLayoutSize(widthDimension:.fractionalWidth(1 / CGFloat(columns)),heightDimension:.fractionalHeight(1)))
            item.contentInsets = NSDirectionalEdgeInsets(top:3,leading:3,bottom:3,trailing:3)
            let row = NSCollectionLayoutGroup.horizontal(layoutSize:NSCollectionLayoutSize(widthDimension:.fractionalWidth(1),heightDimension:.fractionalWidth(1 / CGFloat(columns))),
                                                         repeatingSubitem:item,count:columns)
            let section = NSCollectionLayoutSection(group:row)
            section.contentInsets = NSDirectionalEdgeInsets(top:0,leading:0,bottom:10,trailing:0)
            section.boundarySupplementaryItems = [NSCollectionLayoutBoundarySupplementaryItem(
                layoutSize:NSCollectionLayoutSize(widthDimension:.fractionalWidth(1),heightDimension:.estimated(30)),
                elementKind:UICollectionView.elementKindSectionHeader,alignment:.top)]
            return section
        }
        let grid = UICollectionView(frame:.zero,collectionViewLayout:layout)
        grid.backgroundColor = .clear
        grid.delegate = context.coordinator
        grid.contentInsetAdjustmentBehavior = .never
        context.coordinator.begin(grid)
        return grid
    }

    func updateUIView(_ grid: UICollectionView, context: Context) {
        if grid.contentInset.bottom != foot {
            grid.contentInset.bottom = foot
            grid.verticalScrollIndicatorInsets.bottom = foot
        }
        context.coordinator.take(self)
    }

    final class Keeper: NSObject, UICollectionViewDelegate {
        private var now: StickerGrid
        private var known = [String:OwnSticker]()
        private var source: UICollectionViewDiffableDataSource<Part,Place>!
        private weak var grid: UICollectionView?
        private var drag: UILongPressGestureRecognizer!
        private var dragging = false
        private var filled = false

        init(_ now: StickerGrid) { self.now = now }

        func begin(_ grid: UICollectionView) {
            self.grid = grid
            let cell = UICollectionView.CellRegistration<UICollectionViewCell,Place> { [weak self] cell,_,place in self?.fill(cell,place) }
            let title = UICollectionView.SupplementaryRegistration<UICollectionViewCell>(elementKind:UICollectionView.elementKindSectionHeader) { [weak self] cell,_,index in
                let recent = self?.source.sectionIdentifier(for:index.section) == .recent
                cell.contentConfiguration = UIHostingConfiguration {
                    Group { if recent { Words("Recent") } else { Words("My stickers") } }
                        .font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
                        .frame(maxWidth:.infinity,alignment:.leading).accessibilityAddTraits(.isHeader).modifier(FeedbackCover())
                }.margins(.horizontal,6).margins(.vertical,5)
            }
            source = UICollectionViewDiffableDataSource(collectionView:grid) { grid,index,place in
                grid.dequeueConfiguredReusableCell(using:cell,for:index,item:place)
            }
            source.supplementaryViewProvider = { grid,_,index in grid.dequeueConfiguredReusableSupplementary(using:title,for:index) }
            source.reorderingHandlers.canReorderItem = { [weak self] place in self?.now.moving == true && place.part == .own }
            source.reorderingHandlers.didReorder = { [weak self] change in
                // The one that was dragged is taken out and put in again.
                guard let id = change.difference.insertions.compactMap({ step -> String? in
                    if case .insert(_,let place,_) = step { return place.id } else { return nil }
                }).first, let self else { return }
                let order = change.finalSnapshot.itemIdentifiers(inSection:.own).map(\.id)
                guard let index = order.firstIndex(of:id) else { return }
                // The page hears of it later. Until then the grid would go back to the old order.
                now.all = order.compactMap { self.known[$0] }
                now.place(id,index)
            }
            drag = UILongPressGestureRecognizer(target:self,action:#selector(drag(_:)))
            drag.minimumPressDuration = 0.12
            drag.isEnabled = false
            grid.addGestureRecognizer(drag)
        }

        @objc private func drag(_ press: UILongPressGestureRecognizer) {
            guard let grid else { return }
            switch press.state {
            case .began:
                guard let index = grid.indexPathForItem(at:press.location(in:grid)) else { return }
                dragging = grid.beginInteractiveMovementForItem(at:index)
            case .changed: if dragging { grid.updateInteractiveMovementTargetPosition(press.location(in:grid)) }
            case .ended:
                guard dragging else { return }
                // It says where the sticker went before it comes back from this.
                grid.endInteractiveMovement()
                DispatchQueue.main.async { [self] in dragging = false; show() }
            default:
                guard dragging else { return }
                grid.cancelInteractiveMovement()
                dragging = false
                show()
            }
        }

        func take(_ next: StickerGrid) {
            let turned = next.moving != now.moving
            now = next
            drag.isEnabled = next.moving
            show(again:turned)
        }

        /// While one is being dragged, the others wait with what is new.
        private func show(again: Bool = false) {
            guard !dragging else { return }
            let before = known
            known = Dictionary(now.all.map { ($0.id,$0) },uniquingKeysWith:{ one,_ in one })
            var rows = NSDiffableDataSourceSnapshot<Part,Place>()
            if !now.recent.isEmpty {
                rows.appendSections([.recent])
                rows.appendItems(now.recent.map { Place(part:.recent,id:$0.id) })
            }
            if !now.all.isEmpty {
                rows.appendSections([.own])
                rows.appendItems(now.all.map { Place(part:.own,id:$0.id) },toSection:.own)
            }
            if now.makes, let first = rows.sectionIdentifiers.first, let before = rows.itemIdentifiers(inSection:first).first {
                rows.insertItems([Place(part:first,id:StickerGrid.new)],beforeItem:before)
            }
            // How many there are is part of each one’s name.
            let old = source.snapshot()
            let there = Set(old.itemIdentifiers)
            let all = again || old.itemIdentifiers != rows.itemIdentifiers
            rows.reconfigureItems(rows.itemIdentifiers.filter { there.contains($0) && (all || before[$0.id] != known[$0.id]) })
            source.apply(rows,animatingDifferences:filled && grid?.window != nil && !UIAccessibility.isReduceMotionEnabled)
            filled = filled || !now.all.isEmpty
            DispatchQueue.main.async { [weak self] in self?.look() }
        }

        private var sight = [String]()

        private func look() {
            guard let grid, grid.window != nil else { return }
            grid.layoutIfNeeded()
            var seen = Set<String>()
            let ids = grid.indexPathsForVisibleItems.sorted().compactMap { source.itemIdentifier(for:$0)?.id }.filter { $0 != StickerGrid.new && seen.insert($0).inserted }
            guard ids != sight else { return }
            sight = ids
            now.see(ids)
        }

        func scrollViewDidEndDecelerating(_ scroll: UIScrollView) { look() }
        func scrollViewDidEndDragging(_ scroll: UIScrollView, willDecelerate goes: Bool) { if !goes { look() } }
        func scrollViewDidEndScrollingAnimation(_ scroll: UIScrollView) { look() }
        func scrollViewDidScrollToTop(_ scroll: UIScrollView) { look() }

        private func fill(_ cell: UICollectionViewCell, _ place: Place) {
            if place.id == StickerGrid.new {
                cell.configurationUpdateHandler = nil
                cell.contentConfiguration = UIHostingConfiguration {
                    NewStickerButton(photos:{ [weak self] in self?.now.photos() },files:{ [weak self] in self?.now.files() }).ignoresSafeArea()
                }.margins(.all,0)
                cell.isAccessibilityElement = false
                cell.accessibilityCustomActions = nil
                return
            }
            guard let sticker = known[place.id] else { return }
            let moving = now.moving
            cell.configurationUpdateHandler = { cell,state in
                cell.contentConfiguration = UIHostingConfiguration {
                    StickerCell(sticker:sticker,moving:moving).opacity(state.isHighlighted && !moving && sticker.path != nil ? 0.5 : 1)
                        // At the edge of the screen it keeps its size.
                        .ignoresSafeArea()
                }.margins(.all,0)
            }
            let list = place.part == .recent ? now.recent : now.all
            let index = list.firstIndex { $0.id == place.id } ?? 0
            cell.isAccessibilityElement = true
            cell.accessibilityLabel = "Sticker \(index + 1) of \(list.count)" + (sticker.path == nil ? ", not here yet" : "")
            cell.accessibilityTraits = moving || sticker.path == nil ? .image : .button
            cell.accessibilityHint = moving || sticker.path == nil ? nil : "Sends it"
            func action(_ name: String, _ act: @escaping () -> Void) -> UIAccessibilityCustomAction { UIAccessibilityCustomAction(name:name) { _ in act(); return true } }
            let id = place.id
            if moving {
                cell.accessibilityCustomActions = (index > 0 ? [action("Move back") { [weak self] in self?.now.place(id,index - 1) }] : [])
                    + (index + 1 < list.count ? [action("Move forward") { [weak self] in self?.now.place(id,index + 1) }] : [])
            } else {
                cell.accessibilityCustomActions = (place.part == .own && list.count > 1 ? [action("Move") { [weak self] in self?.now.move() }] : [])
                    + [action("Remove") { [weak self] in self?.now.remove(id) }]
            }
        }

        func collectionView(_ grid: UICollectionView, shouldHighlightItemAt index: IndexPath) -> Bool { !now.moving }

        func collectionView(_ grid: UICollectionView, didSelectItemAt index: IndexPath) {
            grid.deselectItem(at:index,animated:false)
            guard !now.moving, let place = source.itemIdentifier(for:index), let sticker = known[place.id], sticker.path != nil else { return }
            now.send(sticker)
        }

        func collectionView(_ grid: UICollectionView, contextMenuConfigurationForItemsAt indexes: [IndexPath], point: CGPoint) -> UIContextMenuConfiguration? {
            guard !now.moving, indexes.count == 1, let place = source.itemIdentifier(for:indexes[0]), let sticker = known[place.id] else { return nil }
            let look: UIContextMenuContentPreviewProvider? = sticker.path.map { path in {
                let page = UIHostingController(rootView:Sticker(path:path,thumbnail:sticker.sides,side:260).padding(12).modifier(FeedbackCover()))
                page.view.backgroundColor = .clear
                page.preferredContentSize = page.sizeThatFits(in:CGSize(width:320,height:320))
                return page
            } }
            return UIContextMenuConfiguration(identifier:nil,previewProvider:look) { [weak self] _ in
                guard let self else { return nil }
                let move = UIAction(title:ScreenCover.own("Move"),image:UIImage(systemName:"arrow.up.and.down.and.arrow.left.and.right")) { _ in self.now.move() }
                let remove = UIAction(title:ScreenCover.own("Remove"),image:UIImage(systemName:"trash"),attributes:.destructive) { _ in self.now.remove(place.id) }
                return UIMenu(children:place.part == .own && self.now.all.count > 1 ? [move,remove] : [remove])
            }
        }
    }
}
