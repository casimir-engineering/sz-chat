import SwiftUI

/// An address or coordinates in the words of a message.
struct MessagePlace: TextAttribute {
    /// As it is written there.
    var text: String
    /// What the map is asked for.
    var query: String
    /// "22.5431,114.0579", where those were written.
    var point: String?

    /// What a tap opens. Nothing is asked of a map before that.
    var address: String {
        let free = CharacterSet(charactersIn:"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~")
        let asked = (point ?? query).addingPercentEncoding(withAllowedCharacters:free) ?? ""
        return "https://maps.apple.com/?" + (point.map { "ll=\($0)&q=" } ?? "q=") + asked
    }

    @MainActor func open() { if let url = URL(string:address) { UIApplication.shared.open(url) } }

    /// Those that came with a message or its translation, in the order in which they stand there.
    static func all(_ item: JSON) -> [MessagePlace] {
        item.rows("places").prefix(200).compactMap { row in
            guard let text = row.text("text").nonempty else { return nil }
            var point: String?
            if let lat = (row["lat"] as? NSNumber)?.doubleValue, let lon = (row["lon"] as? NSNumber)?.doubleValue, abs(lat) <= 90, abs(lon) <= 180 {
                point = plain(lat) + "," + plain(lon)
            }
            return MessagePlace(text:text,query:row.text("query").nonempty ?? text,point:point)
        }
    }

    /// Never as 1.0E-5.
    private static func plain(_ number: Double) -> String {
        var shown = String(format:"%.7f",locale:Locale(identifier:"en_US_POSIX"),number)
        while shown.hasSuffix("0") { shown.removeLast() }
        if shown.hasSuffix(".") { shown.removeLast() }
        return shown
    }

    /// Words that somebody chose. Nil where no map could be asked for them.
    static func chosen(_ words: String) -> MessagePlace? {
        let text = words.split(whereSeparator:\.isWhitespace).joined(separator:" ")
        guard (2...150).contains(text.count), text.contains(where:{ $0.isLetter || $0.isNumber }) else { return nil }
        return MessagePlace(text:text,query:text)
    }

    /// Where `words` stand in `text` from `from` on, but not inside a longer number or word.
    fileprivate static func find(_ words: [UInt16], in text: [UInt16], from: Int) -> Range<Int>? {
        guard let first = words.first, let last = words.last, words.count <= text.count else { return nil }
        var at = from
        while at + words.count <= text.count {
            let end = at + words.count
            if text[at] == first, text[at..<end].elementsEqual(words),
               !(at > 0 && joins(text[at - 1]) && joins(first)), !(end < text.count && joins(last) && joins(text[end])) { return at..<end }
            at += 1
        }
        return nil
    }

    /// Chinese and Japanese are written without spaces, so there only the other letters and numbers make a longer word.
    private static func joins(_ unit: UInt16) -> Bool {
        guard unit < 0x530, let sign = Unicode.Scalar(unit) else { return false }
        return sign.properties.isAlphabetic || (48...57).contains(unit)
    }
}

extension MessageWords {
    /// The same words, with the places in them as links.
    func with(_ places: [MessagePlace]) -> MessageWords {
        guard !places.isEmpty else { return self }
        let texts = parts.map { Array($0.text.utf16) }
        var found = [Int:[MessageLink]](), part = 0, from = 0
        for place in places {
            // The signs in it are not in the words that are shown.
            let words = [place.text,MessageWords.read(place.text).plain].map { Array($0.utf16) }
            search: for at in part..<max(part,parts.count) {
                for words in words {
                    guard let range = MessagePlace.find(words,in:texts[at],from:at == part ? from : 0) else { continue }
                    part = at; from = range.upperBound
                    var shown = place
                    shown.text = String(decoding:words,as:UTF16.self)
                    if !parts[at].block {
                        var start = range.lowerBound
                        // One address can come in two pieces, with nothing between them.
                        if let last = found[at]?.last, last.end == start, let before = last.place, before.point == nil, shown.point == nil {
                            start = last.start
                            shown.text = before.text + shown.text
                            shown.query = before.query + shown.query
                            found[at]?.removeLast()
                        }
                        found[at,default:[]].append(MessageLink(start:start,end:range.upperBound,address:shown.address,place:shown))
                    }
                    break search
                }
            }
        }
        guard !found.isEmpty else { return self }
        return MessageWords(parts:parts.enumerated().map { at,part in
            guard let new = found[at] else { return part }
            var part = part
            let places = new.filter { place in
                !part.links.contains { !$0.address.hasPrefix("tel:") && $0.start < place.end && place.start < $0.end } &&
                // Partly hidden, it would tell what is hidden.
                !part.marks.contains { $0.start < place.end && place.start < $0.end &&
                    ($0.mark == .code || $0.mark == .hidden && !($0.start <= place.start && place.end <= $0.end)) }
            }
            part.links = (part.links.filter { link in !places.contains { $0.start < link.end && link.start < $0.end } } + places).sorted { $0.start < $1.start }
            return part
        })
    }
}

/// Behind the words of a message: where its places are drawn, for a finger that is held on one.
struct HeldPlaces: UIViewRepresentable {
    struct Spot: Equatable { let frame: CGRect; let place: MessagePlace }
    let spots: [Spot]

    static func spots(_ all: Text.LayoutKey.Value, _ page: GeometryProxy) -> [Spot] {
        all.flatMap { text in
            let origin = page[text.origin]
            return text.layout.flatMap { line in
                line.compactMap { run in run[MessagePlace.self].map { Spot(frame:run.typographicBounds.rect.offsetBy(dx:origin.x,dy:origin.y),place:$0) } }
            }
        }
    }

    func makeUIView(context: Context) -> Mark { Mark() }
    func updateUIView(_ view: Mark, context: Context) { view.spots = spots }

    final class Mark: UIView {
        var spots = [Spot]()
        init() { super.init(frame:.zero); isUserInteractionEnabled = false }
        required init?(coder: NSCoder) { nil }
        override func didMoveToWindow() {
            super.didMoveToWindow()
            if window != nil { RowPlace.mark(self) }
        }
        func place(at: CGPoint) -> MessagePlace? { spots.first { $0.frame.insetBy(dx:-3,dy:-3).contains(at) }?.place }
    }
}
