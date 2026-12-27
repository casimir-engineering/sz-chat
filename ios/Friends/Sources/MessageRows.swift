import SwiftUI

// How the messages of a chat stand together: what one person wrote in a row looks like one piece, and photos sent
// together are one row.

/// Where a message stands among those that the same person sent one after the other.
enum RowPlacing: Equatable {
    case alone, first, middle, last
    var isFirst: Bool { self == .alone || self == .first }
    var isLast: Bool { self == .alone || self == .last }
}

/// What stands in one line of a chat: a message, or the photos of an album.
struct HistoryRow: Identifiable {
    /// An album is named after its first photo.
    let id: String
    let items: [JSON]
    var place = RowPlacing.alone
    /// The first message that was new when the chat was opened.
    var startsNew = false
    /// The messages up to here that weren’t sent, on the last row of them.
    var unsent = [JSON]()
    var item: JSON { items[0] }

    /// Oldest first, as the messages come.
    static func rows(_ items: [JSON], new: String?) -> [HistoryRow] {
        var seen = Set<String>()
        let items = items.filter { seen.insert($0.text("item_id")).inserted }
        var rows = [HistoryRow]()
        rows.reserveCapacity(items.count)
        var at = 0
        while at < items.count {
            var photos = [items[at]]
            at += 1
            if fits(photos[0],first:true) {
                while at < items.count, photos.count < 10 {
                    let next = items[at]
                    guard fits(next), writer(next) == writer(photos[0]), together(photos[photos.count - 1],next), next.text("item_id") != new,
                          next.text("caption").isEmpty || photos.allSatisfy({ $0.text("caption").isEmpty }) else { break }
                    photos.append(next)
                    at += 1
                }
            }
            if photos.count > 1, photos.allSatisfy({ !$0.object("album").isEmpty }) {
                photos.sort { ($0.object("album")["index"] as? Int ?? 0) < ($1.object("album")["index"] as? Int ?? 0) }
            }
            rows.append(HistoryRow(id:photos[0].text("item_id"),items:photos,startsNew:photos.contains { $0.text("item_id") == new }))
        }
        placeAll(&rows)
        var unsent = [JSON]()
        for at in rows.indices {
            unsent += rows[at].items.filter(MessageEnd.failed)
            if !unsent.isEmpty, at == rows.count - 1 || !rows[at + 1].items.contains(where:MessageEnd.failed) { rows[at].unsent = unsent; unsent = [] }
        }
        return rows
    }

    /// Whether a photo didn’t come. What the library says about it has no place in an album.
    private static func missing(_ item: JSON) -> Bool {
        item.text("direction") == "in" && ["failed","cancelled"].contains(item.text("state"))
    }

    private static func fits(_ item: JSON, first: Bool = false) -> Bool {
        guard item.text("kind") == "transfer", !item.flag("sticker"), first || item.object("quote").isEmpty,
              item.object("done").isEmpty, item.object("feedback").isEmpty, !missing(item) else { return false }
        let message = MessageContent(item)
        return ["photo","video"].contains(message.media) && AlbumPhoto.size(message,item) != nil
    }

    /// Whether [newer] goes on with the album that [older] is in. Where the library doesn't say, photos sent within a minute do.
    private static func together(_ older: JSON, _ newer: JSON) -> Bool {
        let one = older.object("album"), other = newer.object("album")
        if !one.isEmpty || !other.isEmpty { return !one.text("id").isEmpty && one.text("id") == other.text("id") }
        if let from = sent(older), let to = sent(newer) { return (0...60_000).contains(to - from) }
        guard let from = minutes(older), let to = minutes(newer) else { return false }
        return (0...1).contains(to - from)
    }

    static func writer(_ item: JSON) -> String? {
        guard ["message","transfer"].contains(item.text("kind")), item.text("event").isEmpty else { return nil }
        if item.text("direction") == "out" { return "out" }
        return "in " + (item.text("sender_id").nonempty ?? item.text("group_sender").nonempty ?? item.text("sender"))
    }

    private static func sent(_ item: JSON) -> Int? { (item["sent_ms"] as? NSNumber)?.intValue }

    private static func minutes(_ item: JSON) -> Int? {
        let parts = item.text("time_label").split(separator:":")
        guard parts.count == 2, let hours = Int(parts[0]), let minutes = Int(parts[1]) else { return nil }
        return hours * 60 + minutes
    }

    private static func placeAll(_ rows: inout [HistoryRow]) {
        // Whether each one goes on where the one before it ended.
        var joined = [Bool](repeating:false,count:rows.count)
        var known: Int?
        for at in rows.indices {
            let item = rows[at].item
            guard let who = writer(item) else { known = nil; continue }
            let now = minutes(item)
            if at > 0, !rows[at].startsNew, let before = rows[at - 1].items.last, writer(before) == who {
                if let to = sent(item), let from = sent(before) { joined[at] = (0...300_000).contains(to - from) }
                // The library leaves out the time of a message that came soon after another.
                else if let now { joined[at] = known.map { (0...5).contains(now - $0) } ?? false }
                else { joined[at] = item.text("time_label").isEmpty }
            }
            if let now { known = now }
        }
        for at in rows.indices {
            let first = !joined[at], last = at == rows.count - 1 || !joined[at + 1]
            rows[at].place = first ? last ? .alone : .first : last ? .last : .middle
        }
    }

    /// About how high it will be, until it was drawn.
    var guess: CGFloat { drawn + (unsent.isEmpty ? 0 : 38) }

    private var drawn: CGFloat {
        if items.count > 1 { return 330 }
        switch item.text("kind") {
        case "message":
            let text = item.text("text")
            let lines = max(1,(text.utf16.count + 33) / 34) + text.utf8.lazy.filter { $0 == 10 }.count
            return CGFloat(20 + 21 * lines) + (place.isFirst ? 7 : 2) + (item.object("quote").isEmpty ? 0 : 45)
        case "transfer": return ["photo","video"].contains(item.text("media")) ? 260 : 80
        default: return 40
        }
    }
}

/// A row that isn’t a message: a day, or something that happened.
struct HistoryLine: View {
    let item: JSON
    /// The chat it is in.
    var chat: String?

    static func shows(_ item: JSON) -> Bool { !["message","transfer"].contains(item.text("kind")) || item.text("event") == "call" }

    var body: some View {
        if item.text("event") == "call" && !item.object("call").isEmpty {
            // Its edges stand where those of the messages do, which leave room for their tail.
            CallLine(item:item,chat:chat).padding(.horizontal,8)
        } else if item.text("kind") == "day" {
            Text(item.text("label")).shown().font(.caption.bold()).padding(7).background(.regularMaterial, in: Capsule())
        } else { words }
    }

    private var words: some View {
        Text(verbatim:item.text("text").nonempty ?? item.text("label")).font(.caption).multilineTextAlignment(.center)
            .padding(.horizontal,10).padding(.vertical,6).background(.regularMaterial, in: Capsule())
            .frame(maxWidth:.infinity)
    }
}

/// The picture of whoever wrote a message in a group.
struct SenderFace: View {
    static let side: CGFloat = 34
    let item: JSON
    let open: (() -> Void)?

    static func avatar(_ item: JSON) -> JSON {
        let own = item.object("sender_avatar")
        guard own.isEmpty else { return own }
        let id = item.text("sender_id")
        if !id.isEmpty, let friend = Friends.shared.list.rows("rows").first(where:{ $0.text("conversation_id") == id })?.object("avatar"), !friend.isEmpty { return friend }
        let name = MessageContent(item).sender
        // Two of the same name are told apart by what stands after the dot.
        let words = (name.components(separatedBy:" · ").first ?? name).split(whereSeparator:\.isWhitespace)
        let letters = words.count > 1 ? [words[0],words[words.count - 1]] : Array(words.prefix(1))
        let colors = ["#29689D","#96613B","#4F6097","#1E786A","#90477C","#764F9D"]
        // The same colour for a name every time.
        let place = name.unicodeScalars.reduce(0) { ($0 &* 31 &+ Int($1.value)) & 0xffffff }
        return ["initials":letters.compactMap(\.first).map(String.init).joined().uppercased().nonempty ?? "?","color":colors[place % colors.count]]
    }

    var body: some View {
        let face = Avatar(row:["avatar":Self.avatar(item)],size:Self.side)
        if let open {
            Button(action:open) { face.contentShape(Circle()) }.buttonStyle(.plain).keepsTaps()
                .accessibilityLabel(MessageContent(item).sender).accessibilityHint("Opens the profile")
        } else { face }
    }
}
