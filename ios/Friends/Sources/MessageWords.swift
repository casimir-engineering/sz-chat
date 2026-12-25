import Foundation

// What people write in a message may mean harm. So only these few signs change how it looks: never its size or colour,
// never what an address says. A link shows its whole address, and that is where it leads.

/// The words of a message without the signs in it, and what those say. The same rules as in the Android app.
struct MessageWords {
    enum Mark: String, CaseIterable {
        case bold = "**", italic = "__", strike = "~~", hidden = "||", code = "`", block = "```"
        fileprivate var sign: [UInt16] { Array(rawValue.utf16) }
    }
    struct Marked { let mark: Mark; let start: Int; let end: Int }

    /// Words that are drawn as one text. All places count in UTF-16.
    struct Part {
        let text: String
        var marks: [Marked] = []
        var links: [MessageLink] = []
        /// Code that stands by itself.
        var block = false
        var hidden: [Marked] { marks.filter { $0.mark == .hidden } }
        /// With other signs for what is hidden.
        var masked: String { block ? text : MessageWords.mask(text,hidden.map { $0.start..<$0.end }) }
    }

    let parts: [Part]

    /// As it can be copied.
    var plain: String { parts.map(\.text).joined(separator:"\n") }
    var masked: String { parts.map(\.masked).joined(separator:"\n") }
    var hides: Bool { parts.contains { !$0.hidden.isEmpty } }

    private final class Kept { let words: MessageWords; init(_ words: MessageWords) { self.words = words } }
    private static let known: NSCache<NSString, Kept> = { let all = NSCache<NSString, Kept>(); all.countLimit = 600; return all }()

    static func read(_ raw: String) -> MessageWords {
        if let kept = known.object(forKey:raw as NSString) { return kept.words }
        let words = MessageWords(parts:Reader(clean(raw)).parts())
        known.setObject(Kept(words),forKey:raw as NSString)
        return words
    }

    /// For one line elsewhere, such as a quote or the list of chats. What is hidden stays hidden, also where the end was cut off.
    static func preview(_ raw: String) -> String {
        guard Mark.allCases.contains(where:{ raw.contains($0.rawValue) }) || raw.unicodeScalars.contains(where:turns) else { return raw }
        return MessageWords(parts:Reader(clean(raw),cut:raw.hasSuffix("…") || raw.count >= 240).parts()).masked
    }

    /// The same for a piece out of the middle of a message, with the words that were searched for.
    static func excerpt(_ pieces: [(text: String, match: Bool)]) -> [(text: String, match: Bool)] {
        let raw = pieces.map(\.text).joined()
        guard Mark.allCases.contains(where:{ raw.contains($0.rawValue) }) || raw.unicodeScalars.contains(where:turns) else { return pieces }
        // Signs that nobody writes stand around what was found while the others are read.
        let from: Character = "\u{e000}", to: Character = "\u{e001}"
        var text = pieces.map { $0.match ? "\(from)\($0.text)\(to)" : $0.text }.joined()
        // It can begin in the middle of what is hidden.
        if let end = text.range(of:Mark.hidden.rawValue), end.lowerBound > text.startIndex, !text[text.index(before:end.lowerBound)].isWhitespace,
           end.upperBound == text.endIndex || !(text[end.upperBound].isLetter || text[end.upperBound].isNumber || text[end.upperBound] == from) {
            text = Mark.hidden.rawValue + text.drop(while:{ $0.isWhitespace })
        }
        var found = [(text: String, match: Bool)](), piece = "", match = false
        for letter in MessageWords(parts:Reader(clean(text),cut:true).parts()).masked {
            if letter == from || letter == to {
                if !piece.isEmpty { found.append((piece,match)); piece = "" }
                match = letter == from
            } else { piece.append(letter) }
        }
        if !piece.isEmpty { found.append((piece,match)) }
        return found
    }

    static func mask(_ text: String, _ places: [Range<Int>]) -> String {
        guard !places.isEmpty else { return text }
        let places = places.sorted { $0.lowerBound < $1.lowerBound }
        var shown = "", at = 0, next = 0, until = 0
        for letter in text {
            while next < places.count, places[next].lowerBound <= at { until = max(until,places[next].upperBound); next += 1 }
            let covered = at < until && !letter.isWhitespace
            shown.append(covered ? "▒" : letter)
            at += letter.utf16.count
        }
        return shown
    }

    // They change the order in which the letters around them are drawn, so that an address could look like another one.
    private static func turns(_ sign: Unicode.Scalar) -> Bool { (0x202a...0x202e).contains(sign.value) || (0x2066...0x2069).contains(sign.value) }
    private static func clean(_ raw: String) -> String {
        raw.unicodeScalars.contains(where:turns) ? String(String.UnicodeScalarView(raw.unicodeScalars.filter { !turns($0) })) : raw
    }

    /// A pair of signs in a text as it was typed: where it begins, the words between, and where it ends.
    struct Place { let mark: Mark; let from: Int; let start: Int; let end: Int; let to: Int }

    /// The signs that are read as such. From the outside in.
    static func places(_ raw: String) -> [Place] {
        guard Mark.allCases.contains(where:{ raw.contains($0.rawValue) }), !raw.unicodeScalars.contains(where:turns) else { return [] }
        let reader = Reader(raw)
        _ = reader.parts()
        return reader.places
    }

    private static let languages: Set<String> = ["bash","c","cpp","css","go","html","java","javascript","js","json","kotlin","python","rust",
        "sh","sql","swift","text","ts","typescript","xml","yaml"]

    private final class Reader {
        private let raw: [UInt16]
        /// The end of the text is missing.
        private let cut: Bool
        private let addresses: [Range<Int>]
        private var next = 0
        private(set) var places = [Place]()
        private var done = [Part]()
        private var words = [UInt16]()
        private var marks = [Marked]()
        private static let order: [(mark: Mark, sign: [UInt16])] = [Mark.block,.code,.bold,.italic,.strike,.hidden].map { ($0,$0.sign) }
        private static let line = UInt16(10)

        init(_ text: String, cut: Bool = false) {
            let units = Array(text.utf16)
            raw = units
            self.cut = cut
            // An address keeps every sign in it.
            addresses = MessageLink.web(text).map { link in
                var end = link.end
                for sign in ["**","~~","||","`"] {
                    if let at = Self.find(Array(sign.utf16),in:units,from:link.start,to:end) { end = at }
                }
                if Self.has(units,Mark.italic.sign,link.start - 2), Self.has(units,Mark.italic.sign,end - 2) { end -= 2 }
                return link.start..<max(end,link.start + 1)
            }
        }

        private static func has(_ raw: [UInt16], _ sign: [UInt16], _ at: Int) -> Bool {
            guard at >= 0, at + sign.count <= raw.count else { return false }
            for i in sign.indices where raw[at + i] != sign[i] { return false }
            return true
        }
        private static func find(_ sign: [UInt16], in raw: [UInt16], from: Int, to: Int? = nil) -> Int? {
            var at = from
            while at + sign.count <= raw.count, to.map({ at < $0 }) ?? true { if has(raw,sign,at) { return at }; at += 1 }
            return nil
        }
        private static func space(_ unit: UInt16) -> Bool { Unicode.Scalar(unit)?.properties.isWhitespace ?? false }
        private static func digit(_ unit: UInt16) -> Bool { (48...57).contains(unit) }
        private static func letter(_ unit: UInt16) -> Bool { digit(unit) || (65...90).contains(unit) || (97...122).contains(unit) }

        func parts() -> [Part] {
            walk(0,raw.count,[])
            finish(false)
            return done
        }

        private func address(_ at: Int) -> Range<Int>? {
            while next < addresses.count && addresses[next].upperBound <= at { next += 1 }
            return next < addresses.count && addresses[next].contains(at) ? addresses[next] : nil
        }

        private func walk(_ from: Int, _ to: Int, _ open: Set<Mark>) {
            // Once a sign has no end, none after it has one. So long texts are read quickly too.
            var endless = Set<Mark>()
            var at = from
            while at < to {
                if let address = address(at) {
                    let end = min(address.upperBound,to)
                    words += raw[at..<end]
                    at = end
                    continue
                }
                guard let (mark,sign) = Self.order.first(where:{ !open.contains($0.mark) && !endless.contains($0.mark) && Self.has(raw,$0.sign,at) && opens($0.mark,$0.sign,at,to,open) }) else {
                    words.append(raw[at]); at += 1; continue
                }
                let start = at + sign.count
                guard let end = close(mark,sign,start,to) ?? (cut ? to : nil) else {
                    endless.insert(mark); words.append(raw[at]); at += 1; continue
                }
                places.append(Place(mark:mark,from:at,start:start,end:end,to:min(end + sign.count,to)))
                switch mark {
                case .block:
                    finish(false)
                    var body = String(decoding:raw[start..<end],as:UTF16.self)
                    if let first = body.firstIndex(of:"\n"), MessageWords.languages.contains(body[..<first].trimmingCharacters(in:.whitespaces).lowercased()) {
                        body = String(body[body.index(after:first)...])
                    }
                    words = Array(body.trimmingCharacters(in:.newlines).utf16)
                    finish(true)
                case .code:
                    let begin = words.count
                    words += raw[start..<end]
                    marks.append(Marked(mark:mark,start:begin,end:words.count))
                default:
                    let begin = words.count
                    walk(start,end,open.union([mark]))
                    if words.count > begin { marks.append(Marked(mark:mark,start:begin,end:words.count)) }
                }
                at = min(end + sign.count,to)
            }
        }

        private func opens(_ mark: Mark, _ sign: [UInt16], _ at: Int, _ to: Int, _ open: Set<Mark>) -> Bool {
            let start = at + sign.count
            if start >= to || mark == .block && !open.isEmpty { return false }
            if mark == .block || mark == .code { return true }
            if Self.space(raw[start]) { return false }
            let before = at > 0 ? raw[at - 1] : nil
            switch mark {
            case .italic: return before.map { !Self.letter($0) && $0 != 95 } ?? true
            case .bold: return !(before.map(Self.digit) == true && Self.digit(raw[start]))
            default: return true
            }
        }

        private func close(_ mark: Mark, _ sign: [UInt16], _ start: Int, _ to: Int) -> Int? {
            var from = start
            while var at = Self.find(sign,in:raw,from:from) {
                if at + sign.count > to { return nil }
                if mark == .code {
                    return at > start && !raw[start..<at].contains(Self.line) ? at : nil
                }
                if mark == .block { return raw[start..<at].allSatisfy(Self.space) ? nil : at }
                // "***" ends with its last two.
                while at + sign.count < to && raw[at + sign.count] == sign[0] { at += 1 }
                let inside = addresses.contains { at > $0.lowerBound && at < $0.upperBound }
                let after = at + sign.count < raw.count ? raw[at + sign.count] : nil
                if !inside, at > start, !Self.space(raw[at - 1]), mark != .italic || !(after.map(Self.letter) ?? false),
                   raw[start..<at].contains(where:{ $0 != sign[0] }) { return at }
                from = at + sign.count
            }
            return nil
        }

        private func finish(_ block: Bool) {
            defer { words = []; marks = [] }
            var shown = words
            if !block {
                // The line that a block of code stands on is its own.
                let first = !done.isEmpty && words.first == Self.line ? 1 : 0
                let last = words.count < raw.count && words.last == Self.line ? words.count - 1 : words.count
                let end = max(first,last)
                if first > 0 || end < words.count {
                    marks = marks.compactMap { mark in
                        let from = min(max(mark.start - first,0),end - first), to = min(max(mark.end - first,0),end - first)
                        return from < to ? Marked(mark:mark.mark,start:from,end:to) : nil
                    }
                    shown = Array(words[first..<end])
                }
            }
            guard !shown.isEmpty else { return }
            let text = String(decoding:shown,as:UTF16.self)
            done.append(block ? Part(text:text,block:true) : Self.part(text,marks))
        }

        private static func part(_ text: String, _ marks: [Marked]) -> Part {
            let code = marks.filter { $0.mark == .code }
            let links = MessageLink.all(text).filter { link in !code.contains { $0.start < link.end && link.start < $0.end } }
            guard !links.isEmpty else { return Part(text:text,marks:marks) }
            // A link looks the same from its first letter to its last, and is hidden as a whole or not at all.
            let whole = marks.compactMap { mark -> Marked? in
                let touched = links.filter { $0.start < mark.end && mark.start < $0.end && !(mark.start <= $0.start && $0.end <= mark.end) }
                guard !touched.isEmpty else { return mark }
                if mark.mark == .hidden {
                    return Marked(mark:.hidden,start:min(mark.start,touched.map(\.start).min()!),end:max(mark.end,touched.map(\.end).max()!))
                }
                let start = touched.filter { $0.start <= mark.start }.map(\.end).max() ?? mark.start
                let end = touched.filter { $0.end >= mark.end && $0.start >= start }.map(\.start).min() ?? mark.end
                return start < end ? Marked(mark:mark.mark,start:start,end:end) : nil
            }
            return Part(text:text,marks:whole,links:links)
        }
    }
}
