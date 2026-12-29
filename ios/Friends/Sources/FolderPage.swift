import SwiftUI

/// All folders in one list. Dragging one sorts it, puts it into another one or takes it out.
struct FolderManager: View {
    @EnvironmentObject private var core: Friends
    @ObservedObject private var steps = FolderSteps.shared
    @State private var editor: FolderEdit?
    @State private var shown: String?
    @State private var moving: FolderMove?
    @State private var deleting = [ChatFolder]()
    @State private var deed: FolderDeed?
    @State private var query = ""
    @Environment(\.foundRow) private var found
    /// The search of the settings led to the row for a new folder.
    @State private var lit = false
    @State private var marked = false

    var body: some View {
        Group {
            if let book = steps.book(core) {
                FolderTree(book:book,query:$query,open:{ shown = $0 },create:{ parent in
                    if let book = core.folderBook { editor = FolderEdit(book:book,parent:parent,tab:parent == nil ? core.tabName(nil) : nil) }
                },move:{ moving = FolderMove(folders:[$0]) },mute:{ deed = .mute($0) },delete:{ deleting = [$0] },lit:lit)
                    .ignoresSafeArea(.container)
            } else {
                List { Button(words:"Reload folders") { core.refreshFolders() } }
            }
        }
        // Inside the screen, so that names in it are covered as well.
        .modifier(FolderNote(side:16))
        .task {
            guard found?.title == "New folder", !marked else { return }
            marked = true
            try? await Task.sleep(for:.milliseconds(400))
            lit = true
            try? await Task.sleep(for:.milliseconds(1_250))
            lit = false
        }
        .screen("Chat folders").navigationBarTitleDisplayMode(.inline)
        .coveredSheet(item:$editor) { FolderEditor(edit:$0) }
        .coveredSheet(item:$moving) { FolderMover(what:$0) { ListNotes.shared.change = $0 } }
        .navigationDestination(item:$shown) { id in FolderSettings(id:id) { shown = nil } }
        .modifier(FolderActions(deed:$deed))
        .modifier(DeleteFolders(folders:$deleting) { if let error = $0 { core.notice = error } })
    }
}

/// A folder as its row shows it.
struct FolderLine: Equatable {
    let folder: ChatFolder
    let level: Int
    /// Folders are in it.
    let holds: Bool
    let open: Bool
    let count: Int
    /// While searching: the folders it is in.
    var path: String?
    var last = false
    var nested = true
    var id: String { folder.id }

    var chats: String { count == 0 ? "No chats" : count == 1 ? "1 chat" : "\(count) chats" }
}

/// How a row looks at the moment.
private struct FolderLook: Equatable {
    var height: CGFloat = 56
    var indent: CGFloat = 24
    /// Its place while it is dragged.
    var faded = false
    /// Its chip is still on the way to it.
    var landing = false
    var covered = false
}

private struct FolderLineView: View {
    static let arrow: CGFloat = 44, picture: CGFloat = 36, handle: CGFloat = 52
    let line: FolderLine
    let look: FolderLook
    let turn: () -> Void
    @Environment(\.displayScale) private var scale
    @Environment(\.accessibilityReduceMotion) private var reduced

    static func start(_ line: FolderLine, _ indent: CGFloat) -> CGFloat {
        line.path != nil || !line.nested ? 16 : arrow + CGFloat(line.level) * indent
    }

    var body: some View {
        let start = Self.start(line,look.indent)
        HStack(spacing:12) {
            FolderIcon(folder:line.folder,size:Self.picture)
            VStack(alignment:.leading,spacing:1) {
                Text(verbatim:line.folder.name).font(.body).foregroundStyle(.primary)
                HStack(spacing:0) {
                    if let path = line.path, !path.isEmpty { Text(verbatim:path).truncationMode(.head); Text(verbatim:" · ").shown() }
                    Text(verbatim:line.chats + (line.folder.quiet ? " · Muted" : "")).shown().layoutPriority(1)
                }.font(.subheadline).foregroundStyle(.secondary)
            }.lineLimit(1)
            Spacer(minLength:0)
        }
        .padding(.leading,start).padding(.trailing,line.path == nil ? Self.handle : 16)
        .frame(height:look.height)
        .overlay(alignment:.leading) {
            if line.holds && line.path == nil {
                Button(action:turn) {
                    Image(systemName:"chevron.forward").shown().font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
                        .rotationEffect(.degrees(line.open ? 90 : 0)).animation(reduced ? nil : .easeOut(duration:0.2),value:line.open)
                        .frame(width:Self.arrow,height:look.height).contentShape(Rectangle())
                }.buttonStyle(.plain).padding(.leading,start - Self.arrow)
            }
        }
        .overlay(alignment:.trailing) {
            if line.path == nil {
                Image(systemName:"line.3.horizontal").shown().foregroundStyle(.tertiary).frame(width:Self.handle,height:look.height)
            }
        }
        .overlay(alignment:.bottom) {
            if !line.last { Color(uiColor:.separator).frame(height:1 / scale).padding(.leading,start + Self.picture + 12) }
        }
        .opacity(look.landing ? 0 : look.faded ? 0.35 : 1)
        .redacted(reason:look.covered ? .placeholder : [])
    }
}

/// The folder under the finger.
private struct FolderChip: View {
    let folder: ChatFolder
    /// How many move, if there are folders in it.
    let count: Int
    let most: CGFloat
    var body: some View {
        HStack(spacing:10) {
            FolderIcon(folder:folder,size:32)
            Text(verbatim:folder.name).font(.body).lineLimit(1)
            if count > 1 {
                Text(count.formatted()).font(.caption.bold().monospacedDigit()).foregroundStyle(.white)
                    .padding(.horizontal,6).frame(minWidth:21,minHeight:21).background(Color.accentColor,in:Capsule())
            }
        }
        .padding(.leading,8).padding(.trailing,14).padding(.vertical,8)
        .background(Color(uiColor:.tertiarySystemGroupedBackground),in:Capsule())
        .background(Capsule().fill(Color(uiColor:.systemBackground)).shadow(color:.black.opacity(0.28),radius:9,y:4))
        .frame(maxWidth:most).fixedSize(horizontal:false,vertical:true)
    }
}

private struct FolderTree: UIViewRepresentable {
    var book: FolderBook
    @Binding var query: String
    let open: (String) -> Void
    /// A new folder, in this one if there is one.
    let create: (String?) -> Void
    let move: (ChatFolder) -> Void
    let mute: (ChatFolder) -> Void
    let delete: (ChatFolder) -> Void
    /// The row for a new folder is marked.
    let lit: Bool
    @EnvironmentObject var core: Friends

    func makeCoordinator() -> Keeper { Keeper(self) }
    func makeUIView(context: Context) -> UIView { context.coordinator.begin() }
    func updateUIView(_ view: UIView, context: Context) {
        context.coordinator.accent = AppearanceModifier.accent(context.environment.solar)
        context.coordinator.take(self,covered:context.environment.redactionReasons.contains(.placeholder))
    }
    static func dismantleUIView(_ view: UIView, coordinator: Keeper) { coordinator.leave() }

    enum Part: Hashable { case top, tab(String) }
    enum Place: Hashable { case new, hint, search, nothing, folder(String), empty(String) }

    /// Where the folder would go.
    enum Target: Equatable {
        case into(String)
        /// Between two rows of a part, the dragged one left out.
        case gap(String,above:String?,below:String?,level:Int)
    }

    struct Drag {
        let folder: ChatFolder
        let level: Int
        let start: CGPoint
        let time = Date()
        /// It was lifted by holding the row, not at its handle.
        let held: Bool
        var finger: CGPoint
        var moved = false
        var target: Target?
        let chip: UIView
    }

    final class Keeper: NSObject, UICollectionViewDelegate, UIGestureRecognizerDelegate {
        private var now: FolderTree
        private var covered = false
        /// The chip on its way to its row.
        private weak var flying: UIView?
        private var list: UICollectionView!
        private let root = UIView()
        private var source: UICollectionViewDiffableDataSource<Part,Place>!
        /// The folders of each part, as they are listed.
        private var parts = [(tab:String,lines:[FolderLine])]()
        private var looks = [String:FolderLook]()
        private var headings = false
        private var drag: Drag?
        private var landing: String?
        private var tint: (id:String,strong:Bool)?
        private var grip: UILongPressGestureRecognizer!
        private var hold: UILongPressGestureRecognizer!
        private var second: SecondFinger!
        /// Until when rows glide under the finger.
        private var gliding = Date.distantPast
        /// Until when the ground behind the rows is needed. Otherwise a row that is swiped shows the page behind it.
        private var ground = Date.distantPast
        private let line = UIView(), ring = UIView(), frame = UIView(), anchor = UIButton(type:.system)
        private var scroller: CADisplayLink?
        private var opening: DispatchWorkItem?
        private var closed = Set(UserDefaults.standard.stringArray(forKey:"closedFolders") ?? [])
        /// Behind the rows of each part, so that no gap shows while they glide.
        private var cards = [String:UIView]()
        private var size: NSKeyValueObservation?
        private let ticks = UISelectionFeedbackGenerator()
        var accent = AppearanceModifier.accent(nil) { didSet { line.backgroundColor = accent } }
        /// Room for the bar with Undo.
        private let foot: CGFloat = 84

        init(_ now: FolderTree) { self.now = now }

        private var still: Bool { UIAccessibility.isReduceMotionEnabled }
        private var searching: Bool { !now.query.isEmpty }
        private var mirrored: Bool { list.effectiveUserInterfaceLayoutDirection == .rightToLeft }

        // The list

        func begin() -> UIView {
            let layout = UICollectionViewCompositionalLayout { [weak self] index,space in
                let part = self?.source?.sectionIdentifier(for:index)
                var look = UICollectionLayoutListConfiguration(appearance:.insetGrouped)
                // Clear, or it would cover what lies behind the rows; the list has the same color.
                look.backgroundColor = .clear
                look.showsSeparators = part == .top
                look.headerMode = part != .top && self?.headings == true ? .supplementary : .none
                look.trailingSwipeActionsConfigurationProvider = { self?.swipe($0) }
                let section = NSCollectionLayoutSection.list(using:look,layoutEnvironment:space)
                // A row that goes to another tab passes in front of the heading.
                for title in section.boundarySupplementaryItems { title.zIndex = -1 }
                return section
            }
            list = UICollectionView(frame:.zero,collectionViewLayout:layout)
            list.backgroundColor = .systemGroupedBackground
            // The rows get their real heights only once they are shown.
            size = list.observe(\.contentSize) { [weak self] _,_ in
                MainActor.assumeIsolated { if let self { self.lay(self.parts.map(\.tab)) } }
            }
            list.delegate = self
            list.keyboardDismissMode = .onDrag
            list.contentInset.bottom = foot
            list.autoresizingMask = [.flexibleWidth,.flexibleHeight]
            root.addSubview(list)

            let cell = UICollectionView.CellRegistration<UICollectionViewListCell,Place> { [weak self] cell,_,place in self?.fill(cell,place) }
            let title = UICollectionView.SupplementaryRegistration<UICollectionViewListCell>(elementKind:UICollectionView.elementKindSectionHeader) { [weak self] cell,_,index in
                guard let self, case .tab(let tab)? = source.sectionIdentifier(for:index.section) else { return }
                var words = UIListContentConfiguration.groupedHeader()
                words.text = name(tab)
                cell.contentConfiguration = words
            }
            source = UICollectionViewDiffableDataSource(collectionView:list) { $0.dequeueConfiguredReusableCell(using:cell,for:$1,item:$2) }
            source.supplementaryViewProvider = { list,_,index in list.dequeueConfiguredReusableSupplementary(using:title,for:index) }

            for view in [line,frame] { view.isHidden = true; view.isUserInteractionEnabled = false; view.layer.zPosition = 10; list.addSubview(view) }
            line.backgroundColor = accent
            ring.backgroundColor = .secondarySystemGroupedBackground
            ring.layer.borderWidth = 2
            ring.layer.cornerRadius = 5
            line.addSubview(ring)
            frame.layer.borderWidth = 2
            frame.layer.cornerRadius = 10
            anchor.showsMenuAsPrimaryAction = true
            anchor.preferredMenuElementOrder = .fixed
            anchor.isAccessibilityElement = false
            anchor.isUserInteractionEnabled = false
            root.addSubview(anchor)

            grip = UILongPressGestureRecognizer(target:self,action:#selector(pressed))
            grip.minimumPressDuration = 0
            hold = UILongPressGestureRecognizer(target:self,action:#selector(pressed))
            for press in [grip!,hold!] { press.delegate = self; list.addGestureRecognizer(press) }
            second = SecondFinger { [weak self] in self?.stop() }
            second.delegate = self
            root.addGestureRecognizer(second)
            NotificationCenter.default.addObserver(self,selector:#selector(stop),name:UIApplication.willResignActiveNotification,object:nil)
            NotificationCenter.default.addObserver(self,selector:#selector(covering),name:UIWindow.didBecomeKeyNotification,object:nil)
            root.registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { [weak self] (_: UIView,_: UITraitCollection) in self?.show(animated:false) }
            return root
        }

        func take(_ next: FolderTree, covered: Bool) {
            let first = parts.isEmpty && source.snapshot().numberOfItems == 0, typed = next.query != now.query
            let lit = next.lit != now.lit
            now = next
            if lit, let row = source.indexPath(for:.new), let cell = list.cellForItem(at:row) { cell.setNeedsUpdateConfiguration() }
            if covered, !self.covered {
                // A picture is taken for feedback. The chip shows a name and can't be covered.
                stop()
                flying?.removeFromSuperview()
                land()
            }
            self.covered = covered
            // What comes from other devices waits until the folder is dropped.
            if drag == nil { show(animated:!first && !typed) } else if searching { stop() }
        }

        func leave() { stop() }

        private func name(_ tab: String) -> String { now.core.linkedApps.first { $0.id == tab }?.name ?? ScreenCover.own("Chats") }

        private func lines() -> [(tab:String,lines:[FolderLine])] {
            let core = now.core, book = now.book
            func line(_ folder: ChatFolder, _ level: Int, holds: Bool, path: String? = nil) -> FolderLine {
                FolderLine(folder:folder,level:level,holds:holds,open:!closed.contains(folder.id) && drag.map { !$0.moved || $0.folder.id != folder.id } ?? true,
                           count:folder.all.filter(core.shows).count,path:path,nested:book.nested)
            }
            func ended(_ lines: [FolderLine]) -> [FolderLine] { var lines = lines; if !lines.isEmpty { lines[lines.count - 1].last = true }; return lines }
            if searching {
                let found = book.folders.filter { PickMatch.matches(now.query,$0.name) }.map { line($0,0,holds:false,path:book.path($0)) }
                return found.isEmpty ? [] : [("chats",ended(found))]
            }
            guard !book.folders.isEmpty else { return [] }
            let inside = Dictionary(grouping:book.folders,by:\.parent)
            func walk(_ folders: [ChatFolder], _ level: Int) -> [FolderLine] {
                folders.flatMap { folder -> [FolderLine] in
                    let held = inside[folder.id] ?? [], own = line(folder,level,holds:!held.isEmpty)
                    return [own] + (own.open ? walk(held,level + 1) : [])
                }
            }
            let tops = inside[nil] ?? []
            guard core.tabName(nil) != nil else { return [("chats",ended(walk(tops,0)))] }
            let tabs = Dictionary(grouping:tops) { core.tab(of:$0,in:book)?.id ?? "chats" }
            return (["chats"] + core.linkedApps.map(\.id)).map { ($0,ended(walk(tabs[$0] ?? [],0))) }
        }

        private var height: CGFloat {
            let traits = root.traitCollection
            func font(_ style: UIFont.TextStyle) -> CGFloat { UIFont.preferredFont(forTextStyle:style,compatibleWith:traits).lineHeight }
            return max(56,ceil(font(.body) + font(.subheadline) + 15))
        }

        private func look(_ id: String, _ indent: CGFloat, _ height: CGFloat) -> FolderLook {
            FolderLook(height:height,indent:indent,faded:drag?.folder.id == id,landing:landing == id,covered:covered)
        }

        private var known: [String:FolderLine] { Dictionary(parts.flatMap(\.lines).map { ($0.id,$0) },uniquingKeysWith:{ a,_ in a }) }

        private func show(animated: Bool) {
            let before = known, parts = lines(), book = now.book
            // Also the ones that are closed, so that opening one moves nothing sideways.
            let deepest = book.folders.map { book.above($0).count }.max() ?? 0
            let indent = deepest > 4 ? 96 / CGFloat(deepest) : 24, height = height
            self.parts = parts
            let heads = !searching && !book.folders.isEmpty && now.core.tabName(nil) != nil
            var next = NSDiffableDataSourceSnapshot<Part,Place>()
            next.appendSections([.top])
            next.appendItems([.new])
            if book.folders.isEmpty { next.appendItems([.hint]) }
            if PickSearch.needed(book.folders.count) || searching { next.appendItems([.search]) }
            if searching && parts.isEmpty { next.appendItems([.nothing]) }
            for part in parts {
                next.appendSections([.tab(part.tab)])
                next.appendItems(part.lines.isEmpty ? [.empty(part.tab)] : part.lines.map { .folder($0.id) })
            }
            let looks = Dictionary(uniqueKeysWithValues:parts.flatMap(\.lines).map { ($0.id,look($0.id,indent,height)) })
            let old = source.snapshot(), changed = parts.flatMap(\.lines).filter { line in before[line.id].map { $0 != line || self.looks[line.id] != looks[line.id] } ?? false }
            self.looks = looks
            let kept = Set(old.itemIdentifiers)
            next.reconfigureItems(changed.map { .folder($0.id) }.filter(kept.contains))
            let same = old.sectionIdentifiers == next.sectionIdentifiers && old.itemIdentifiers == next.itemIdentifiers
                && old.sectionIdentifiers.allSatisfy { old.itemIdentifiers(inSection:$0) == next.itemIdentifiers(inSection:$0) }
            if heads != headings { headings = heads; list.collectionViewLayout.invalidateLayout() }
            defer { for index in list.indexPathsForVisibleItems { list.cellForItem(at:index).map { act($0,index) } } }
            guard !same || !changed.isEmpty else { return }
            if animated && !same && !still {
                gliding = Date() + 0.25
                ground = Date() + 0.45
                // Rows that close are gone at once. Fading, they would stand outside their card.
                for case .folder(let id) in old.itemIdentifiers where next.indexOfItem(.folder(id)) == nil {
                    if let index = source.indexPath(for:.folder(id)) { list.cellForItem(at:index)?.layer.mask = CALayer() }
                }
                DispatchQueue.main.asyncAfter(deadline:.now() + 0.5) { [weak self] in if let self { self.lay(self.parts.map(\.tab)) } }
                UIView.animate(withDuration:0.2) { self.source.apply(next,animatingDifferences:true); self.list.layoutIfNeeded(); self.lay(parts.map(\.tab)) }
            } else {
                source.apply(next,animatingDifferences:false)
                list.layoutIfNeeded()
                lay(parts.map(\.tab))
            }
        }

        /// A little rounder than the rows at both ends, so that it is never seen beside them.
        private func round(_ card: UIView) { card.layer.cornerRadius = min(28,card.bounds.height / 2) }

        /// What can be done with a row also depends on the ones beside it, so it is set again after each change.
        private func act(_ cell: UICollectionViewCell, _ index: IndexPath) {
            guard case .folder(let id)? = source.itemIdentifier(for:index), let line = known[id] else { return }
            cell.accessibilityCustomActions = actions(line)
        }

        func collectionView(_ list: UICollectionView, willDisplay cell: UICollectionViewCell, forItemAt index: IndexPath) { act(cell,index) }

        private func lay(_ tabs: [String]) {
            for (tab,card) in cards where !tabs.contains(tab) { card.removeFromSuperview(); cards[tab] = nil }
            let needed = landing != nil || ground > Date()
            for tab in tabs {
                cards[tab]?.isHidden = !needed
                guard let section = source.index(for:.tab(tab)), let count = source.sectionIdentifier(for:section).map({ source.snapshot().numberOfItems(inSection:$0) }), count > 0,
                      let first = list.layoutAttributesForItem(at:IndexPath(item:0,section:section))?.frame,
                      let last = list.layoutAttributesForItem(at:IndexPath(item:count - 1,section:section))?.frame else { continue }
                // Not from the row's own left edge: it may be swiped aside.
                let place = CGRect(x:(list.bounds.width - first.width) / 2,y:first.minY,width:first.width,height:last.maxY - first.minY)
                if let card = cards[tab] { if card.frame != place { card.frame = place; round(card) }; continue }
                let card = UIView(frame:place)
                card.backgroundColor = .secondarySystemGroupedBackground
                card.isUserInteractionEnabled = false
                card.isHidden = !needed
                card.layer.cornerCurve = .continuous
                round(card)
                card.layer.zPosition = -2
                list.insertSubview(card,at:0)
                cards[tab] = card
            }
        }

        func scrollViewDidScroll(_ scroll: UIScrollView) { lay(parts.map(\.tab)) }

        private func fill(_ cell: UICollectionViewListCell, _ place: Place) {
            cell.accessories = []
            cell.layer.mask = nil
            cell.isAccessibilityElement = false
            cell.accessibilityCustomActions = nil
            cell.accessibilityValue = nil
            cell.configurationUpdateHandler = nil
            let covered = covered
            func words<Content: View>(@ViewBuilder _ content: @escaping () -> Content) {
                cell.contentConfiguration = UIHostingConfiguration { content().redacted(reason:covered ? .placeholder : []) }
            }
            switch place {
            case .new:
                words { Label("New folder",systemImage:"folder.badge.plus").shown().foregroundStyle(Color.accentColor) }
                cell.isAccessibilityElement = true
                cell.accessibilityLabel = "New folder"
                cell.accessibilityTraits = .button
                cell.configurationUpdateHandler = { [weak self] cell,state in
                    var ground = UIBackgroundConfiguration.listGroupedCell().updated(for:state)
                    if let self, now.lit { ground.backgroundColor = wash(0.2) }
                    cell.backgroundConfiguration = ground
                }
            case .hint: words { Words("Folders keep chats together that belong together.").foregroundStyle(.secondary) }
            case .search:
                let query = now.$query
                words { FolderSearch(query:query) }
            case .nothing: words { NothingFound() }
            case .empty: words { Words("No folders").foregroundStyle(.secondary) }
            case .folder(let id):
                guard let line = known[id], let look = looks[id] else { return }
                cell.contentConfiguration = UIHostingConfiguration {
                    FolderLineView(line:line,look:look) { [weak self] in self?.turn(id) }
                }.margins(.all,0).minSize(height:look.height)
                cell.configurationUpdateHandler = { [weak self] cell,state in
                    var ground = UIBackgroundConfiguration.listGroupedCell().updated(for:state)
                    if self?.landing == id { ground.backgroundColor = .clear }
                    else if let self, let tint, tint.id == id { ground.backgroundColor = wash(tint.strong ? 0.2 : 0.1) }
                    cell.backgroundConfiguration = ground
                }
                cell.isAccessibilityElement = true
                cell.accessibilityTraits = .button
                cell.accessibilityLabel = "Folder, " + line.folder.name
                cell.accessibilityValue = [line.path?.nonempty.map { "in " + $0 },line.chats,line.folder.quiet ? "muted" : nil,
                                           line.path == nil && line.nested ? "level \(line.level + 1)" : nil,
                                           line.holds ? line.open ? "open" : "closed" : nil].compactMap { $0 }.joined(separator:", ")
            }
        }

        private func wash(_ share: CGFloat) -> UIColor {
            let accent = accent
            return UIColor { traits in
                func parts(_ color: UIColor) -> [CGFloat] {
                    var red: CGFloat = 0, green: CGFloat = 0, blue: CGFloat = 0, alpha: CGFloat = 0
                    color.resolvedColor(with:traits).getRed(&red,green:&green,blue:&blue,alpha:&alpha)
                    return [red,green,blue]
                }
                let mixed = zip(parts(accent),parts(.secondarySystemGroupedBackground)).map { $0 * share + $1 * (1 - share) }
                return UIColor(red:mixed[0],green:mixed[1],blue:mixed[2],alpha:1)
            }
        }

        // What a row does

        private func keep() { UserDefaults.standard.set(closed.sorted(),forKey:"closedFolders") }

        private func turn(_ id: String) {
            guard drag == nil else { return }
            if closed.remove(id) == nil { closed.insert(id) }
            keep()
            show(animated:true)
        }

        func collectionView(_ list: UICollectionView, shouldHighlightItemAt index: IndexPath) -> Bool { shouldSelect(index) }
        func collectionView(_ list: UICollectionView, shouldSelectItemAt index: IndexPath) -> Bool { shouldSelect(index) }
        private func shouldSelect(_ index: IndexPath) -> Bool {
            switch source.itemIdentifier(for:index) { case .new, .folder: return drag == nil; default: return false }
        }

        func collectionView(_ list: UICollectionView, didSelectItemAt index: IndexPath) {
            list.deselectItem(at:index,animated:true)
            switch source.itemIdentifier(for:index) {
            case .new: now.create(nil)
            case .folder(let id): now.open(id)
            default: break
            }
        }

        private func swipe(_ index: IndexPath) -> UISwipeActionsConfiguration? {
            guard drag == nil, case .folder(let id)? = source.itemIdentifier(for:index), let folder = now.book.folder(id) else { return nil }
            let delete = UIContextualAction(style:.destructive,title:"Delete") { [weak self] _,_,done in self?.now.delete(folder); done(false) }
            delete.image = UIImage(systemName:"trash")
            return UISwipeActionsConfiguration(actions:[delete])
        }

        private func menu(_ folder: ChatFolder) -> [UIAction] {
            func entry(_ words: String, _ image: String, _ act: @escaping () -> Void) -> UIAction {
                UIAction(title:words,image:UIImage(systemName:image)) { _ in act() }
            }
            let core = now.core, page = now
            var all = [entry("Edit folder","folder") { page.open(folder.id) }]
            if core.nestsFolders {
                all.append(entry("New folder inside","folder.badge.plus") { page.create(folder.id) })
                all.append(entry("Move to folder","folder.badge.gearshape") { page.move(folder) })
            }
            if core.mutesFolders {
                if let around = folder.mutedIn {
                    if let outer = page.book.folder(around) { all.append(entry(FolderMute.with(outer),"bell.slash") { page.open(outer.id) }) }
                } else if folder.muted { all.append(entry("Unmute","bell") { core.muteFolder(folder.id,false) }) }
                else { all.append(entry("Mute","bell.slash") { page.mute(folder) }) }
            }
            let delete = entry("Delete","trash") { page.delete(folder) }
            delete.attributes = .destructive
            return all + [delete]
        }

        private func offer(_ folder: ChatFolder, at point: CGPoint) {
            let entries = menu(folder)
            anchor.frame = CGRect(x:point.x - 1,y:point.y - 1,width:2,height:2)
            if #available(iOS 17.4,*) {
                anchor.menu = UIMenu(children:entries)
                // The menu opens where the button was drawn last.
                DispatchQueue.main.async { self.anchor.performPrimaryAction() }
                return
            }
            var top = root.window?.rootViewController
            while let next = top?.presentedViewController { top = next }
            let sheet = UIAlertController(title:nil,message:nil,preferredStyle:.actionSheet)
            for entry in entries {
                sheet.addAction(UIAlertAction(title:entry.title,style:entry.attributes == .destructive ? .destructive : .default) { [weak self] _ in
                    self?.anchor.sendAction(entry)
                })
            }
            sheet.addAction(UIAlertAction(title:"Cancel",style:.cancel))
            sheet.popoverPresentationController?.sourceView = anchor
            top?.present(sheet,animated:true)
        }

        /// The moves that are possible, for VoiceOver.
        private func actions(_ line: FolderLine) -> [UIAccessibilityCustomAction] {
            func action(_ words: String, _ act: @escaping () -> Void) -> UIAccessibilityCustomAction {
                UIAccessibilityCustomAction(name:words) { _ in act(); return true }
            }
            let folder = line.folder, id = folder.id, book = now.book, core = now.core
            let menu = action("More") { [weak self] in
                guard let self, let row = frame(of:id) else { return }
                offer(folder,at:list.convert(CGPoint(x:row.midX,y:row.midY),to:root))
            }
            guard line.path == nil else { return [menu] }
            var all = [UIAccessibilityCustomAction]()
            let tab = core.tab(of:folder,in:book)?.id
            let beside = book.inside(folder.parent).filter { folder.parent != nil || core.tab(of:$0,in:book)?.id == tab }
            let place = beside.firstIndex(of:folder) ?? 0
            func step(_ words: String, _ step: FolderStep, open: String? = nil) {
                all.append(action(words) { [weak self] in
                    if let open { self?.closed.remove(open); self?.keep() }
                    FolderSteps.shared.add(step,core)
                })
            }
            if place > 0 { step("Move up",FolderStep(folder:id,parent:folder.parent,before:beside[place - 1].id)) }
            if place + 1 < beside.count { step("Move down",FolderStep(folder:id,parent:folder.parent,after:beside[place + 1].id)) }
            if book.nested, place > 0 {
                let above = beside[place - 1]
                step("Move into “\(above.name)”",FolderStep(folder:id,parent:above.id),open:above.id)
            }
            if let outer = book.folder(folder.parent) {
                step("Move out of “\(outer.name)”",FolderStep(folder:id,parent:outer.parent,after:outer.id,tab:outer.parent == nil ? core.tabName(tab) : nil))
            }
            if line.holds { all.append(action(line.open ? "Close" : "Open") { [weak self] in self?.turn(id) }) }
            return all + [menu]
        }

        // Dragging

        func gestureRecognizer(_ press: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
            guard press === grip || press === hold else { return true }
            guard drag == nil, let index = list.indexPathForItem(at:touch.location(in:list)), case .folder? = source.itemIdentifier(for:index) else { return false }
            guard !searching, let row = list.layoutAttributesForItem(at:index)?.frame else { return press === hold }
            let x = touch.location(in:list).x
            let handle = mirrored ? x < row.minX + FolderLineView.handle : x > row.maxX - FolderLineView.handle
            return handle == (press === grip)
        }

        func gestureRecognizer(_ press: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool { press is SecondFinger }

        @objc private func pressed(_ press: UILongPressGestureRecognizer) {
            switch press.state {
            case .began: lift(press)
            case .changed: move(press.location(in:root))
            case .ended: drop()
            case .cancelled, .failed: back()
            default: break
            }
        }

        /// A call has opened above the page. The finger still belongs to the page then.
        @objc private func covering(_ note: Notification) {
            if let window = note.object as? UIWindow, window !== root.window { stop() }
        }

        /// Everything goes back to where it was.
        @objc private func stop() {
            guard drag != nil else { return }
            for press in [grip!,hold!] { press.isEnabled = false; press.isEnabled = true }
            back()
        }

        private func lift(_ press: UILongPressGestureRecognizer) {
            let point = press.location(in:root)
            guard drag == nil, second.fingers.count < 2, let index = list.indexPathForItem(at:press.location(in:list)), case .folder(let id)? = source.itemIdentifier(for:index),
                  let line = known[id] else { return }
            root.endEditing(true)
            land()
            let chip = UIHostingConfiguration {
                FolderChip(folder:line.folder,count:now.book.within(id).count,most:root.bounds.width * 0.75)
            }.margins(.all,0).makeContentView()
            chip.backgroundColor = .clear
            chip.isUserInteractionEnabled = false
            chip.bounds.size = chip.systemLayoutSizeFitting(UIView.layoutFittingCompressedSize)
            drag = Drag(folder:line.folder,level:line.level,start:point,held:press === hold,finger:point,chip:chip)
            UIImpactFeedbackGenerator(style:.medium).impactOccurred()
            guard !searching else { chip.isHidden = true; return }
            chip.center = spot(point)
            root.addSubview(chip)
            if !still {
                chip.alpha = 0
                chip.transform = CGAffineTransform(scaleX:0.85,y:0.85)
                UIView.animate(withDuration:0.15,delay:0,options:.allowUserInteraction) { chip.alpha = 1; chip.transform = .identity }
            }
            show(animated:false)
            ticks.prepare()
        }

        /// The chip stays above the finger, so that the place under it can be seen.
        private func spot(_ finger: CGPoint) -> CGPoint {
            guard let size = drag?.chip.bounds.size else { return finger }
            let left = size.width / 2 + 8, top = root.safeAreaInsets.top + size.height / 2 + 4
            return CGPoint(x:min(max(finger.x,left),max(left,root.bounds.width - left)),y:max(finger.y - size.height / 2 - 24,top))
        }

        private func move(_ point: CGPoint) {
            guard let from = drag?.start, !searching else { return }
            drag?.finger = point
            drag?.chip.center = spot(point)
            if drag?.moved == false {
                guard hypot(point.x - from.x,point.y - from.y) > 4 else { return }
                drag?.moved = true
                // The folders in it close. Room below in their place, so that the page stays where it is.
                if let id = drag?.folder.id, let line = known[id], line.holds, !closed.contains(id) {
                    let hidden = now.book.within(id).filter { known[$0] != nil }.count - 1
                    list.contentInset.bottom += CGFloat(hidden) * (looks[id]?.height ?? 56)
                    show(animated:true)
                }
                let link = CADisplayLink(target:self,selector:#selector(scroll))
                link.add(to:.main,forMode:.common)
                scroller = link
            }
            aim()
        }

        /// Near an edge the page goes on, faster the nearer.
        @objc private func scroll(_ link: CADisplayLink) {
            guard let drag else { return }
            if gliding > Date() { mark() }
            let top = root.safeAreaInsets.top, bottom = root.bounds.height - root.safeAreaInsets.bottom
            let up = 64 - (drag.finger.y - top), down = 64 - (bottom - drag.finger.y)
            let speed = up > 0 ? -min(up / 64,1) : down > 0 ? min(down / 64,1) : 0
            guard speed != 0 else { return }
            let first = -list.adjustedContentInset.top
            let last = max(first,list.contentSize.height + list.adjustedContentInset.bottom - list.bounds.height)
            let old = list.contentOffset.y, next = min(max(old + speed * 900 * CGFloat(link.targetTimestamp - link.timestamp),min(first,old)),max(last,old))
            guard next != old else { return }
            list.contentOffset.y = next
            aim()
        }

        private func frame(of id: String) -> CGRect? {
            source.indexPath(for:.folder(id)).flatMap { list.layoutAttributesForItem(at:$0)?.frame }
        }

        /// Where the row is drawn now, also while it glides.
        private func seen(_ id: String) -> CGRect? {
            guard let index = source.indexPath(for:.folder(id)) else { return nil }
            return list.cellForItem(at:index)?.layer.presentation()?.frame ?? frame(of:id)
        }

        private func aim() {
            guard let drag, drag.moved else { return }
            let next = target(list.convert(drag.finger,from:root)).flatMap { step($0) == nil ? nil : $0 }
            if next != drag.target {
                self.drag?.target = next
                opening?.cancel()
                if next != nil { ticks.selectionChanged(); ticks.prepare() }
                // A closed one opens when the finger stays.
                if case .into(let id)? = next, let line = known[id], line.holds, !line.open {
                    let open = DispatchWorkItem { [weak self] in
                        guard let self, self.drag?.target == .into(id) else { return }
                        closed.remove(id)
                        keep()
                        show(animated:true)
                        aim()
                    }
                    opening = open
                    DispatchQueue.main.asyncAfter(deadline:.now() + 0.5,execute:open)
                }
            }
            mark()
        }

        /// Rows count with their final places, also while they still glide.
        private func target(_ point: CGPoint) -> Target? {
            guard let drag else { return nil }
            for (number,part) in parts.enumerated() {
                guard let section = source.index(for:.tab(part.tab)) else { continue }
                let head = headings ? list.layoutAttributesForSupplementaryElement(ofKind:UICollectionView.elementKindSectionHeader,at:IndexPath(item:0,section:section))?.frame : nil
                guard let first = list.layoutAttributesForItem(at:IndexPath(item:0,section:section))?.frame else { continue }
                if point.y < first.minY { return point.y >= (head?.minY ?? first.minY - 16) ? gap(part,0,drag) : number > 0 ? gap(parts[number - 1],.max,drag) : nil }
                if part.lines.isEmpty { if point.y < first.maxY { return gap(part,0,drag) }; continue }
                for (index,line) in part.lines.enumerated() {
                    guard let row = frame(of:line.id), point.y < row.maxY else { continue }
                    if line.id == drag.folder.id { return gap(part,index,drag) }
                    let share = (point.y - row.minY) / row.height
                    if now.book.nested && share >= 0.25 && share < 0.75 { return .into(line.id) }
                    return gap(part,share < 0.5 ? index : index + 1,drag)
                }
            }
            return parts.last.map { gap($0,.max,drag) }
        }

        /// Before the row at `index`. Sliding sideways chooses among the levels that are possible there.
        private func gap(_ part: (tab:String,lines:[FolderLine]), _ index: Int, _ drag: Drag) -> Target {
            let above = part.lines.prefix(index).last { $0.id != drag.folder.id }
            let below = part.lines.dropFirst(index).first { $0.id != drag.folder.id }
            let least = below?.level ?? 0
            let most = !now.book.nested ? 0 : above.map { $0.holds && !$0.open ? $0.level : $0.level + 1 } ?? 0
            let slid = (drag.finger.x - drag.start.x) * (mirrored ? -1 : 1)
            return .gap(part.tab,above:above?.id,below:below?.id,level:max(least,min(most,drag.level + Int((slid / 24).rounded()))))
        }

        /// The folder it would be in.
        private func parent(_ target: Target) -> String? {
            switch target {
            case .into(let id): return id
            case .gap(_,let above,_,let level):
                guard let above, let line = known[above] else { return nil }
                if level > line.level { return above }
                let around = now.book.above(line.folder)
                return level > 0 && level <= around.count ? around[level - 1].id : nil
            }
        }

        /// Nil where it is already.
        private func step(_ target: Target) -> FolderStep? {
            guard let drag else { return nil }
            let core = now.core, book = now.book, id = drag.folder.id
            var step = FolderStep(folder:id,parent:parent(target))
            if case .gap(let tab,let above,let below,let level) = target {
                if let above, let line = known[above], level <= line.level {
                    let around = book.above(line.folder)
                    step.after = level < around.count ? around[level].id : above
                }
                if let below, let line = known[below], line.level == level { step.before = below }
                if step.parent == nil, core.tabName(nil) != nil,
                   drag.folder.parent != nil || (core.tab(of:drag.folder,in:book)?.id ?? "chats") != tab { step.tab = tab }
            }
            let next = core.doing(step,in:book)
            guard let moved = next.folder(id) else { return nil }
            let same = next.folders.map(\.id) == book.folders.map(\.id) && moved.parent == drag.folder.parent
                && core.tab(of:moved,in:next)?.id == core.tab(of:drag.folder,in:book)?.id
            return same ? nil : step
        }

        private func paint(_ id: String?, strong: Bool = false) {
            guard tint?.id != id || tint?.strong != strong else { return }
            let old = tint?.id
            tint = id.map { ($0,strong) }
            for one in [old,id] {
                guard let one, let index = source.indexPath(for:.folder(one)) else { continue }
                list.cellForItem(at:index)?.setNeedsUpdateConfiguration()
            }
        }

        /// Its ground goes while its chip is on the way, so that it covers no row it passes.
        private func clear(_ id: String? = nil) {
            guard let id = id ?? landing, let index = source.indexPath(for:.folder(id)) else { return }
            list.cellForItem(at:index)?.setNeedsUpdateConfiguration()
        }

        private func mark() {
            let target = drag?.target
            var into = false
            if case .into? = target { into = true }
            paint(target.flatMap(parent),strong:into)
            frame.isHidden = true
            line.isHidden = true
            switch target {
            case .into(let id)?:
                guard let row = seen(id) else { return }
                frame.layer.borderColor = accent.resolvedColor(with:root.traitCollection).cgColor
                frame.frame = row
                frame.isHidden = false
            case .gap(let tab,let above,_,let level)?:
                guard let section = source.index(for:.tab(tab)), let first = list.layoutAttributesForItem(at:IndexPath(item:0,section:section))?.frame else { return }
                let y = above.flatMap(seen)?.maxY ?? first.minY
                let indent = looks.values.first?.indent ?? 24
                let start = (now.book.nested ? FolderLineView.arrow + CGFloat(level) * indent : 16) + 10
                ring.layer.borderColor = accent.resolvedColor(with:root.traitCollection).cgColor
                line.frame = CGRect(x:mirrored ? first.minX + 6 : first.minX + start,y:y - 1,width:first.width - start - 6,height:2)
                ring.frame = CGRect(x:mirrored ? line.bounds.width : -10,y:-4,width:10,height:10)
                line.isHidden = false
            case nil: break
            }
        }

        private func rest() {
            scroller?.invalidate()
            scroller = nil
            opening?.cancel()
            opening = nil
        }

        private func drop() {
            guard let drag else { return }
            rest()
            guard drag.moved, let target = drag.target, let step = step(target) else {
                back()
                if !drag.moved, drag.held || Date().timeIntervalSince(drag.time) >= hold.minimumPressDuration { offer(drag.folder,at:drag.finger) }
                return
            }
            UIImpactFeedbackGenerator(style:.light).impactOccurred()
            if let into = parent(target) { closed.remove(into); keep() }
            self.drag = nil
            landing = drag.folder.id
            clear()
            mark()
            FolderSteps.shared.add(step,now.core)
            if let book = FolderSteps.shared.book(now.core) { now.book = book }
            show(animated:true)
            settle(drag)
        }

        /// Not possible, or given up: the chip returns.
        private func back() {
            guard let drag else { return }
            rest()
            self.drag = nil
            landing = drag.moved ? drag.folder.id : nil
            clear()
            mark()
            show(animated:true)
            if drag.moved { settle(drag,tinted:false) } else { drag.chip.removeFromSuperview() }
        }

        /// The chip flies to the row.
        private func settle(_ drag: Drag, tinted: Bool = true) {
            let id = drag.folder.id, chip = drag.chip
            flying = chip
            list.layoutIfNeeded()
            let row = frame(of:id).map { list.convert($0,to:root) }
            func done(_ waits: Int = 30) {
                // The row may still be on its way: until it is there, the chip stands for it.
                if waits > 0, landing == id, let now = seen(id), let end = frame(of:id), abs(now.midY - end.midY) > 0.5 {
                    DispatchQueue.main.asyncAfter(deadline:.now() + 1 / 60) { done(waits - 1) }
                    return
                }
                chip.removeFromSuperview()
                guard landing == id else { return }
                landing = nil
                lay(parts.map(\.tab))
                clear(id)
                show(animated:false)
                guard tinted else { return }
                paint(id)
                DispatchQueue.main.asyncAfter(deadline:.now() + 0.5) { [weak self] in
                    guard let self, self.drag == nil, tint?.id == id, let index = source.indexPath(for:.folder(id)), let cell = list.cellForItem(at:index) else { return }
                    UIView.transition(with:cell,duration:still ? 0 : 0.2,options:[.transitionCrossDissolve,.allowUserInteraction]) { self.paint(nil); cell.layoutIfNeeded() }
                }
            }
            UIView.animate(withDuration:still ? 0 : 0.2) { self.list.contentInset.bottom = self.foot }
            guard !still, let row, let line = known[id], let look = looks[id] else { done(); return }
            let start = FolderLineView.start(line,look.indent) - 8 + chip.bounds.width / 2
            UIView.animate(withDuration:0.18,delay:0,options:.curveEaseOut) {
                chip.center = CGPoint(x:self.mirrored ? row.maxX - start : row.minX + start,y:row.midY)
            } completion: { _ in done() }
        }

        /// The last one has to be there before the next one goes.
        private func land() {
            guard landing != nil || tint != nil else { return }
            let id = landing
            landing = nil
            clear(id)
            paint(nil)
            show(animated:false)
        }
    }
}

/// Keeps its field while the list around it changes.
private struct FolderSearch: View {
    @Binding var query: String
    @State private var text = ""
    var body: some View {
        PickSearch(query:$text,count:.max,prompt:"Search folders")
            .onAppear { text = query }
            // The field is drawn first, then the list changes. Together, the button to clear it stays unseen.
            .onChange(of:text) { _,text in DispatchQueue.main.async { if query != text { query = text } } }
            .onChange(of:query) { _,query in if query != text { text = query } }
    }
}

/// Tells when another finger touches the page.
private final class SecondFinger: UIGestureRecognizer {
    private let second: () -> Void
    private(set) var fingers = Set<UITouch>()
    init(_ second: @escaping () -> Void) {
        self.second = second
        super.init(target:nil,action:nil)
        cancelsTouchesInView = false
        delaysTouchesEnded = false
    }
    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        fingers.formUnion(touches)
        if fingers.count > 1 { second() }
    }
    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent) { end(touches) }
    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent) { end(touches) }
    override func reset() { fingers = [] }
    override func canBePrevented(by other: UIGestureRecognizer) -> Bool { false }
    private func end(_ touches: Set<UITouch>) { fingers.subtract(touches); if fingers.isEmpty { state = .failed } }
}
