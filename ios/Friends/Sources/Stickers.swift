import SwiftUI

/// One of the person's own stickers. Its picture may still be on another of their devices.
struct OwnSticker: Hashable, Identifiable {
    let id: String
    let path: String?
    let width: Int
    let height: Int

    init?(_ row: JSON) {
        guard let id = row.text("id").nonempty else { return nil }
        self.id = id
        path = row.text("path").nonempty
        width = row["width"] as? Int ?? 0
        height = row["height"] as? Int ?? 0
    }

    var sides: JSON { ["width":width,"height":height] }
}

/// The stickers the person keeps, the same on all their devices.
final class Stickers: ObservableObject {
    static let shared = Stickers()

    struct Note: Equatable {
        let id = UUID()
        let words: String
        /// Which sticker Undo brings back, and to which place.
        var gone: (id: String, index: Int)?
        static func == (a: Note, b: Note) -> Bool { a.id == b.id }
    }

    @Published private(set) var all = [OwnSticker]()
    /// Those sent last, the newest first.
    @Published private(set) var recent = [String]()
    @Published private(set) var loaded = false
    /// They couldn’t be read. The panel offers to try again.
    @Published private(set) var failed = false
    @Published private(set) var note: Note?
    private var revision: Int?
    private var asked = 0
    /// Who waits for a new sticker, by request. After a lost connection no answer comes.
    private var adding = [UUID:(JSON?) -> Void]()
    private var account = ""
    /// The panel that is open, and what it shows.
    private var panel: UUID?
    private var visible = [String]()
    /// What the library was told of it on this connection.
    private var sight: [String]?
    private var core: Friends { .shared }

    /// The list of chats says when something changed, here or on another device.
    func follow(_ now: Int?) {
        guard now != revision else { return }
        revision = now
        if loaded { load() }
    }

    /// The connection ended. What was read stays until it is read again, so that nothing is empty in between.
    func pause() {
        asked += 1
        revision = nil
        failed = false
        note = nil
        sight = nil
        let left = adding.values
        adding = [:]
        left.forEach { $0(["code":"disconnected"]) }
    }

    /// Those of somebody else are never shown.
    func belong(to now: String) {
        guard !now.isEmpty, now != account else { return }
        let first = account.isEmpty
        account = now
        guard !first else { return }
        loaded = false
        all = []
        recent = []
        load()
    }

    func load(then done: (() -> Void)? = nil) { failed = false; ask("stickers",[:],or:"Couldn’t load your stickers.",done:done) }

    /// What a message shows is kept, or no longer.
    func keep(_ id: String, _ on: Bool) {
        guard on else { remove(id); return }
        ask("sticker_add",["sticker_id":id],or:"Couldn’t add the sticker. Try again.") { self.say(Note(words:"Added to your stickers")) }
    }

    /// A picture from a file, which is copied. `done` gets what went wrong, if anything.
    func add(_ file: URL, at index: Int, done: @escaping (JSON?) -> Void) {
        let id = UUID()
        adding[id] = done
        ask("sticker_add",["path":file.path,"index":index],or:"",failed:{ self.adding.removeValue(forKey:id)?($0) }) {
            self.adding.removeValue(forKey:id)?(nil)
        }
    }

    func say(_ words: String) { say(Note(words:words)) }

    func remove(_ id: String) {
        // Undo needs to know where it was.
        guard loaded else { load { if self.loaded { self.remove(id) } }; return }
        guard let index = all.firstIndex(where:{ $0.id == id }) else { return }
        ask("sticker_remove",["sticker_id":id],or:"Couldn’t remove the sticker. Try again.") { self.say(Note(words:"Removed from your stickers",gone:(id,index))) }
    }

    func undo(_ note: Note) {
        self.note = nil
        guard let gone = note.gone else { return }
        ask("sticker_add",["sticker_id":gone.id,"index":gone.index],or:"Couldn’t undo. Try again.")
    }

    func move(_ id: String, to index: Int) {
        guard let from = all.firstIndex(where:{ $0.id == id }), all.indices.contains(index), from != index else { return }
        all.insert(all.remove(at:from),at:index)
        ask("sticker_place",["sticker_id":id,"index":index],or:"Couldn’t move the sticker. Try again.")
    }

    /// Their pictures come first from the person's other devices. On mobile data only these come.
    func shows(_ ids: [String], in panel: UUID) {
        self.panel = panel
        visible = Array(ids.prefix(60))
        tell(visible)
    }

    /// The panel was closed, or the app is no longer in front. Another one may be open already.
    func hides(_ panel: UUID) {
        guard self.panel == panel else { return }
        self.panel = nil
        visible = []
        tell([])
    }

    private func tell(_ ids: [String]) {
        guard core.ready, core.supportsStickers, ids != sight ?? [] else { return }
        sight = ids
        core.call("stickers_shown",["sticker_ids":ids],showResultMessage:false,failure:{ _ in },done:nil)
    }

    /// Every answer holds the whole collection. Of several under way, only the last one counts.
    private func ask(_ call: String, _ fields: JSON, or words: String, failed other: ((JSON) -> Void)? = nil, done: (() -> Void)? = nil) {
        asked += 1
        let mine = asked
        core.call(call,fields,showResultMessage:false,failure:{ [self] error in
            if let other { other(error); return }
            // Without a connection everything is read again once there is one.
            guard error.text("code") != "disconnected" else { return }
            if call == "stickers" {
                failed = true
                // Asked for from a message, no panel says it.
                if done != nil { core.notice = words }
                return
            }
            if loaded { load() }
            core.notice = error.text("message").nonempty ?? words
        }) { [self] reply in
            if mine == asked {
                all = Self.once(reply.rows("stickers").compactMap(OwnSticker.init),\.id)
                recent = Self.once(reply["recent"] as? [String] ?? [],\.self)
                loaded = true
                // After a new connection the library knows nothing of an open panel.
                tell(visible)
            }
            done?()
        }
    }

    /// The grid can’t hold the same one twice.
    private static func once<Item>(_ list: [Item], _ id: (Item) -> String) -> [Item] {
        var seen = Set<String>()
        return list.filter { seen.insert(id($0)).inserted }
    }

    private func say(_ now: Note) {
        note = now
        UIAccessibility.post(notification:.announcement,argument:now.words)
        DispatchQueue.main.asyncAfter(deadline:.now() + (now.gone != nil ? 6 : now.words.count > 30 ? 4 : 2)) { [weak self] in
            if self?.note == now { self?.note = nil }
        }
    }
}

/// Said for a moment at the bottom of the chat, with what a new sticker needs.
struct StickerNote: ViewModifier {
    /// On the page of a photo, which lies over the chat.
    var viewer = false
    @ObservedObject private var stickers = Stickers.shared
    @ObservedObject private var maker = StickerMaker.shared
    @State private var id = UUID()
    @Environment(\.accessibilityReduceMotion) private var reduced

    func body(content: Content) -> some View {
        let mine = maker.viewers.isEmpty != viewer
        content.overlay(alignment:.bottom) {
            if mine, maker.late, maker.cut == nil {
                HStack(spacing:12) {
                    ProgressView()
                    Words("Making the sticker…").padding(.vertical,11)
                    Button(words:"Cancel") { maker.stop() }.bold().frame(minHeight:44)
                }
                .font(.subheadline).padding(.horizontal,16)
                .background(.regularMaterial,in:RoundedRectangle(cornerRadius:14)).shadow(color:.black.opacity(0.15),radius:6,y:2)
                .padding(.leading,16).padding(.trailing,viewer ? 16 : 60).padding(.bottom,viewer ? 110 : 12)
            } else if mine, let note = stickers.note {
                HStack(spacing:16) {
                    Text(verbatim:note.words).shown().padding(.vertical,11)
                    if note.gone != nil { Button(words:"Undo") { stickers.undo(note) }.bold().frame(minHeight:44) }
                }
                .font(.subheadline).padding(.horizontal,16)
                .background(.regularMaterial,in:RoundedRectangle(cornerRadius:14)).shadow(color:.black.opacity(0.15),radius:6,y:2)
                .padding(.leading,16).padding(.trailing,viewer ? 16 : 60).padding(.bottom,viewer ? 110 : 12)
                .transition(reduced ? .opacity : .move(edge:.bottom).combined(with:.opacity))
            }
        }
        .animation(.snappy(duration:0.25),value:stickers.note)
        .background {
            Color.clear.fullScreenCover(isPresented:Binding(get:{ mine && maker.cut != nil },set:{ if !$0, mine, maker.cut != nil { maker.stop() } })) { StickerCut() }
        }
        .onAppear { if viewer { maker.viewers.insert(id) } else { maker.chats.insert(id) } }
        .onDisappear { maker.viewers.remove(id); maker.chats.remove(id) }
    }
}
