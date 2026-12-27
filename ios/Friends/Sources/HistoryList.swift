import SwiftUI

// The messages of a chat, however many there are. SwiftUI's lazy stack guesses the heights of what is out of sight and
// jumps, or lays out without end, when it is held at its end. A plain stack draws a thousand messages at once. So the rows
// stand in small blocks here. Those far away are only as high as they were, or as they probably are, and whenever a
// height above changes the place on screen is kept in the same frame.

/// Where things were laid out. The system may lay out on another thread, so it is kept behind a lock.
private final class HistoryPlace: @unchecked Sendable {
    struct Known {
        var rows = [(id: String, top: CGFloat, height: CGFloat)]()
        var height: CGFloat = 0
        var top: CGFloat = 0
        /// Its rows were laid out once, and it has its place among the others.
        var laid = false, placed = false
    }
    private let lock = NSLock()
    private var known = Known()
    var now: Known { lock.withLock { known } }
    func change(_ change: (inout Known) -> Void) { lock.withLock { change(&known) } }
}

/// A few rows that are drawn, or left empty, together.
@MainActor final class HistorySeat: ObservableObject {
    @Published var live: Bool
    /// Where its rows are in it, once they were laid out.
    fileprivate let place = HistoryPlace()
    fileprivate var rows: [(id: String, top: CGFloat, height: CGFloat)] { place.now.rows }
    fileprivate var height: CGFloat { place.now.height }
    fileprivate var top: CGFloat { place.now.top }
    fileprivate var laid: Bool { place.now.laid }
    fileprivate var placed: Bool { place.now.placed }
    init(live: Bool) { self.live = live }
}

struct HistoryBlock: Identifiable {
    let id: Int
    let seat: HistorySeat
    fileprivate(set) var rows: [HistoryRow]
    /// Counts up whenever something in it has to be drawn again.
    fileprivate(set) var stamp = 0
}

@MainActor final class HistoryKeeper {
    enum Hold: Equatable {
        case end
        /// The lower edge of a message stays this far below the upper edge of the list.
        case row(String,CGFloat)
        /// A message that was looked for, in the middle.
        case item(String)
        /// The line above the first new message, at the top.
        case new(String)
    }

    /// What is on screen.
    struct Sight {
        var rows: [String:CGRect] = [:]
        var height: CGFloat = 0
        /// How far the end is below the lower edge.
        var below: CGFloat = 0
        var moving = false
    }

    private(set) var blocks = [HistoryBlock]()
    private(set) var hold = Hold.end
    /// Told after the list has moved, never while it is being drawn.
    var seen: ((Sight) -> Void)?
    /// The person scrolled: whether the end is near.
    var moved: ((Bool) -> Void)?
    /// Older messages are wanted.
    var top: (() -> Void)?
    var calm = false

    static let edge: CGFloat = 8
    private var key: AnyHashable?
    private var looks = [String:AnyHashable]()
    private var home = [String:Int]()
    private var next = 0
    /// The message that was looked for last.
    private var sought: String?
    private var updating = false
    private var arrived = false
    /// Of the whole list.
    fileprivate nonisolated let whole = HistoryPlace()
    private var height: CGFloat { whole.now.height }
    private weak var scroll: UIScrollView?
    private var watching = [NSKeyValueObservation]()
    private var applying = false
    /// How far a finger left the list from its end, which would otherwise pull it back at once.
    private var loose: CGFloat = 0
    private var animating = Date.distantPast
    private var looking = false
    private var shown = Set<String>()

    // MARK: What there is

    /// [rows] are only made when [key] is another one. [look]: everything else that changes how a row is drawn.
    func update(_ key: AnyHashable, start: Hold, rows make: () -> [HistoryRow], look: (HistoryRow) -> AnyHashable) -> [HistoryBlock] {
        guard key != self.key else { return blocks }
        self.key = key
        updating = true
        defer { updating = false }
        let rows = make()
        let last = blocks.last?.rows.last?.id
        let opening = blocks.isEmpty
        arrived = !opening && rows.last?.id != last && last.map { id in rows.contains { $0.id == id } } == true
        if case .item(let id) = start { if opening || id != sought { hold = start }; sought = id }
        else { sought = nil; if opening { hold = start } }
        var before = [Int:HistoryBlock]()
        for block in blocks { before[block.id] = block }
        var after = [HistoryBlock](), used = Set<Int>()
        for row in rows {
            if let known = home[row.id], let old = before[known], !used.contains(known) || after.last?.id == known {
                if after.last?.id != known { used.insert(known); after.append(HistoryBlock(id:known,seat:old.seat,rows:[],stamp:old.stamp)) }
            } else {
                if after.last.map({ $0.rows.count >= 6 }) ?? true {
                    next += 1
                    used.insert(next)
                    after.append(HistoryBlock(id:next,seat:HistorySeat(live:false),rows:[]))
                }
                home[row.id] = after[after.count - 1].id
            }
            after[after.count - 1].rows.append(row)
        }
        blocks = after
        open(from:opening)
        for at in blocks.indices {
            let seat = blocks[at].seat
            if !seat.laid { let guess = blocks[at].rows.reduce(0) { $0 + $1.guess }; seat.place.change { $0.height = guess } }
            // Out of sight nothing has to be compared: it is drawn anew when it comes back.
            guard seat.live, let old = before[blocks[at].id], old.rows.count == blocks[at].rows.count else {
                for row in blocks[at].rows { looks[row.id] = seat.live ? look(row) : nil }
                blocks[at].stamp += 1
                continue
            }
            var changed = false
            for (row,was) in zip(blocks[at].rows,old.rows) {
                let now = look(row)
                if row.id != was.id || looks[row.id] != now || !Self.same(row,was) { changed = true }
                looks[row.id] = now
            }
            if changed { blocks[at].stamp += 1 }
        }
        glance(soon:true)
        return blocks
    }

    private static func same(_ a: HistoryRow, _ b: HistoryRow) -> Bool {
        a.place == b.place && a.startsNew == b.startsNew && a.items.count == b.items.count && a.unsent.count == b.unsent.count
            && zip(a.items + a.unsent,b.items + b.unsent).allSatisfy { NSDictionary(dictionary:$0).isEqual(to:$1) }
    }

    /// Which blocks have to be there in the very first frame, or for a jump.
    private func open(from opening: Bool) {
        guard !blocks.isEmpty else { return }
        var from = blocks.count - 1, to = from
        if let id = target, let at = blocks.firstIndex(where:{ $0.rows.contains { Self.has($0,id) } }) { from = at; to = at }
        else if !opening {
            // What came at the end has to be measured before the list can move to it.
            if hold == .end { for block in blocks.suffix(2) { wake(block.seat) } }
            return
        }
        let room = max(scroll?.bounds.height ?? 0,UIScreen.main.bounds.height) * 1.3
        func reach(_ step: Int, _ start: Int) {
            var at = start, sum: CGFloat = 0
            while blocks.indices.contains(at), sum < room {
                wake(blocks[at].seat)
                sum += blocks[at].seat.laid ? blocks[at].seat.height : blocks[at].rows.reduce(0) { $0 + $1.guess }
                at += step
            }
        }
        reach(-1,from)
        reach(1,to)
    }

    private func wake(_ seat: HistorySeat) {
        guard !seat.live else { return }
        // One that is on the page already can only change after this update.
        if updating && seat.placed { DispatchQueue.main.async { seat.live = true } } else { seat.live = true }
    }

    private var target: String? {
        switch hold {
        case .end: return nil
        case .row(let id,_), .item(let id), .new(let id): return id
        }
    }

    private static func has(_ row: HistoryRow, _ id: String) -> Bool { row.id == id || row.items.count > 1 && row.items.contains { $0.text("item_id") == id } }

    // MARK: Where it is

    fileprivate func attach(_ view: UIScrollView) {
        guard scroll !== view else { return }
        scroll = view
        watching = [
            view.observe(\.contentSize) { [weak self] _,_ in MainActor.assumeIsolated { self?.sized() } },
            view.observe(\.contentOffset) { [weak self] _,_ in MainActor.assumeIsolated { self?.offset() } },
        ]
        apply()
        glance(soon:true)
    }

    private var lowest: CGFloat {
        guard let scroll else { return 0 }
        return max(-scroll.adjustedContentInset.top,scroll.contentSize.height + scroll.adjustedContentInset.bottom - scroll.bounds.height)
    }

    /// Where the list begins in what is scrolled. Its end is known exactly.
    private var origin: CGFloat { (scroll?.contentSize.height ?? 0) - Self.edge - height }

    private func frame(_ id: String) -> CGRect? {
        guard let scroll, let seat = blocks.first(where:{ $0.rows.contains { Self.has($0,id) } }),
              let row = seat.rows.first(where:{ Self.has($0,id) }), let place = seat.seat.rows.first(where:{ $0.id == row.id }) else { return nil }
        return CGRect(x:0,y:origin + seat.seat.top + place.top,width:scroll.bounds.width,height:place.height)
    }

    private var holding: Bool { scroll.map { $0.isTracking || $0.isDragging || $0.isDecelerating } ?? false }
    /// The system moves it, as after a tap at the top of the screen.
    private var carried: Bool {
        if #available(iOS 17.4, *), let scroll { return scroll.isScrollAnimating && Date() > animating }
        return false
    }

    private func sized() {
        // It is told with every layout, also when nothing is another size. That is needed while a page opens, for the
        // system moves the list once more after its size is there.
        // A new message comes up from below, with all others.
        let glides = hold == .end && calm && !holding && (arrived || Date() < animating) && !UIAccessibility.isReduceMotionEnabled
        if arrived { arrived = false; if !holding { loose = 0 } }
        apply(glides:glides)
        glance(soon:true)
    }

    private func apply(glides: Bool = false) {
        guard let scroll, scroll.contentSize.height > 0, scroll.bounds.height > 0, height > 0 else { return }
        let inset = scroll.adjustedContentInset, top = -inset.top
        let wanted: CGFloat
        switch hold {
        case .end:
            if holding { wanted = lowest - loose } else { loose = max(0,loose); wanted = max(top,lowest - loose) }
        case .row(let id,let below):
            guard let frame = frame(id) else { return }
            let kept = frame.maxY - below
            wanted = holding ? kept : min(max(kept,top),lowest)
        case .item(let id):
            guard let frame = frame(id) else { return }
            let room = scroll.bounds.height - inset.top - inset.bottom
            wanted = min(max(frame.height > room ? frame.minY - inset.top - 8 : frame.midY - inset.top - room / 2,top),lowest)
        case .new(let id):
            guard let frame = frame(id) else { return }
            wanted = min(max(frame.minY - inset.top,top),lowest)
        }
        guard abs(wanted - scroll.contentOffset.y) > 0.3 else { return }
        applying = true
        defer { applying = false }
        if glides, abs(wanted - scroll.contentOffset.y) < scroll.bounds.height {
            glide(0.3) { scroll.contentOffset.y = wanted }
        } else { scroll.contentOffset.y = wanted }
    }

    private func glide(_ time: Double, _ move: @escaping () -> Void) {
        animating = Date().addingTimeInterval(time)
        // The curve of the keyboard.
        let curve = UIViewPropertyAnimator(duration:time,timingParameters:UICubicTimingParameters(controlPoint1:CGPoint(x:0.22,y:0.42),controlPoint2:CGPoint(x:0.27,y:1)))
        curve.addAnimations(move)
        curve.startAnimation()
    }

    private func offset() {
        guard !applying else { return }
        if holding || carried { anchor() }
        // The last step of a movement can come when it has ended already.
        else if hold == .end, let scroll { loose = min(loose,max(0,lowest - scroll.contentOffset.y)) }
        glance(soon:false)
    }

    /// From now on what is on screen stays there.
    private func anchor() {
        guard let scroll else { return }
        let sight = sight()
        if sight.below <= 40 { hold = .end; loose = lowest - scroll.contentOffset.y; return }
        let floor = scroll.bounds.height - scroll.adjustedContentInset.bottom - scroll.adjustedContentInset.top
        let whole = sight.rows.filter { $0.value.maxY <= floor }.max { $0.value.maxY < $1.value.maxY } ?? sight.rows.min { $0.value.maxY < $1.value.maxY }
        if let (id,frame) = whole { hold = .row(id,frame.maxY + scroll.adjustedContentInset.top) }
    }

    /// The rows on screen, measured from the upper edge of what can be seen.
    private func sight() -> Sight {
        guard let scroll else { return Sight() }
        var sight = Sight(height:scroll.bounds.height - scroll.adjustedContentInset.top - scroll.adjustedContentInset.bottom,
                          below:max(0,lowest - scroll.contentOffset.y),moving:holding)
        let up = scroll.contentOffset.y + scroll.adjustedContentInset.top, start = origin
        for block in blocks where block.seat.live {
            let top = start + block.seat.top - up
            guard top < sight.height, top + block.seat.height > 0 else { continue }
            for row in block.seat.rows where top + row.top < sight.height && top + row.top + row.height > 0 {
                let frame = CGRect(x:0,y:top + row.top,width:scroll.bounds.width,height:row.height)
                sight.rows[row.id] = frame
                if let album = block.rows.first(where:{ $0.id == row.id }), album.items.count > 1 { for item in album.items { sight.rows[item.text("item_id")] = frame } }
            }
        }
        return sight
    }

    /// Looks what is near now: [soon] after this frame, for nothing may change while one is being drawn.
    private func glance(soon: Bool) {
        guard !looking else { return }
        looking = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            looking = false
            near()
        }
    }

    private func near() {
        guard let scroll, scroll.bounds.height > 0, height > 0 else { return }
        let high = scroll.bounds.height, up = scroll.contentOffset.y, start = origin
        var waiting = [(HistorySeat,CGFloat)]()
        for block in blocks {
            let top = start + block.seat.top - up, bottom = top + block.seat.height
            let far = max(top - high,-bottom,0)
            if far > high * 4 { if block.seat.live { block.seat.live = false } }
            else if far < high * 1.6, !block.seat.live { waiting.append((block.seat,far)) }
        }
        // What is about to be seen at once, the rest one after the other.
        waiting.sort { $0.1 < $1.1 }
        for (at,entry) in waiting.enumerated() where at == 0 || entry.1 < high * 0.4 { entry.0.live = true }
        if waiting.count > 1 {
            DispatchQueue.main.asyncAfter(deadline:.now() + .milliseconds(16)) { [weak self] in self?.glance(soon:true) }
        }
        let sight = sight()
        if holding || carried { moved?(sight.below <= 40) }
        seen?(sight)
        if up + scroll.adjustedContentInset.top < high * 3 { top?() }
    }

    // MARK: Moving it

    /// To the end, or to a message.
    func go(_ to: Hold, animated: Bool = false) {
        hold = to
        loose = 0
        guard let scroll, !blocks.isEmpty else { return }
        if to == .end {
            let far = lowest - scroll.contentOffset.y
            if animated, far > 0.3, far < scroll.bounds.height * 1.5, !UIAccessibility.isReduceMotionEnabled {
                applying = true
                glide(0.29) { scroll.contentOffset.y = self.lowest }
                applying = false
                glance(soon:true)
                return
            }
        }
        // Ends a movement that still goes on.
        if scroll.isDecelerating { scroll.setContentOffset(scroll.contentOffset,animated:false) }
        let wake = to == .end || target.flatMap(frame) == nil
        open(from:to == .end)
        // Drawn first, then shown.
        if wake { DispatchQueue.main.asyncAfter(deadline:.now() + .milliseconds(20)) { [weak self] in self?.apply(); self?.glance(soon:true) } }
        else { apply(); glance(soon:true) }
    }

    /// Tells once more what is on screen.
    func tell() { glance(soon:true) }

    /// The room for the list is another one, as when the keyboard comes.
    func resized() {
        guard !holding else { return }
        if hold == .end { go(.end,animated:calm) } else if case .row = hold { glance(soon:true) } else { apply(); glance(soon:true) }
    }
}

struct HistoryList<Row: View>: View {
    let keeper: HistoryKeeper
    let blocks: [HistoryBlock]
    @ViewBuilder let row: (HistoryRow) -> Row

    var body: some View {
        Blocks(whole:keeper.whole) {
            ForEach(blocks) { block in
                Block(block:block,seat:block.seat,row:row).equatable().layoutValue(key:SeatKey.self,value:block.seat.place)
            }
        }.background { Finder(keeper:keeper) }
    }

    private struct Block: View, Equatable {
        let block: HistoryBlock
        @ObservedObject var seat: HistorySeat
        let row: (HistoryRow) -> Row
        nonisolated static func == (a: Self, b: Self) -> Bool { a.block.id == b.block.id && a.block.stamp == b.block.stamp }
        var body: some View {
            if seat.live { Rows(place:seat.place) { ForEach(block.rows) { entry in VStack(spacing:0) { row(entry) }.layoutValue(key:RowKey.self,value:entry.id) } } }
            else { Color.clear.frame(height:seat.height).accessibilityHidden(true) }
        }
    }
}

private struct SeatKey: LayoutValueKey { static let defaultValue: HistoryPlace? = nil }
private struct RowKey: LayoutValueKey { static let defaultValue = "" }

private struct Rows: Layout {
    let place: HistoryPlace
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? 320
        return CGSize(width:width,height:subviews.reduce(0) { $0 + $1.sizeThatFits(ProposedViewSize(width:width,height:nil)).height })
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let room = ProposedViewSize(width:bounds.width,height:nil)
        var top: CGFloat = 0, rows = [(id: String, top: CGFloat, height: CGFloat)]()
        for view in subviews {
            let height = view.sizeThatFits(room).height
            view.place(at:CGPoint(x:bounds.midX,y:bounds.minY + top),anchor:.top,proposal:room)
            rows.append((view[RowKey.self],top,height))
            top += height
        }
        place.change { $0.rows = rows; $0.height = top; $0.laid = true }
    }
}

private struct Blocks: Layout {
    let whole: HistoryPlace
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? 320
        return CGSize(width:width,height:subviews.reduce(0) { $0 + $1.sizeThatFits(ProposedViewSize(width:width,height:nil)).height })
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let room = ProposedViewSize(width:bounds.width,height:nil)
        var top: CGFloat = 0
        for view in subviews {
            view.place(at:CGPoint(x:bounds.minX,y:bounds.minY + top),anchor:.topLeading,proposal:room)
            let here = top
            view[SeatKey.self]?.change { $0.top = here; $0.placed = true }
            top += view.sizeThatFits(room).height
        }
        whole.change { $0.height = top }
    }
}

/// Finds the scroll view that the list is in.
private struct Finder: UIViewRepresentable {
    let keeper: HistoryKeeper
    func makeUIView(context: Context) -> Mark { Mark(keeper) }
    func updateUIView(_ view: Mark, context: Context) {}

    final class Mark: UIView {
        private weak var keeper: HistoryKeeper?
        init(_ keeper: HistoryKeeper) {
            self.keeper = keeper
            super.init(frame:.zero)
            isUserInteractionEnabled = false
        }
        required init?(coder: NSCoder) { nil }
        override func didMoveToWindow() {
            super.didMoveToWindow()
            var above = superview
            while let view = above, !(view is UIScrollView) { above = view.superview }
            if window != nil, let list = above as? UIScrollView { keeper?.attach(list) }
        }
    }
}
