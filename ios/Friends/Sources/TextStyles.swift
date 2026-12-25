import UIKit

/// Gives marked words a style while writing, or takes it away. A style is a pair of the signs that MessageWords reads.
enum TextStyles {
    static let offered: [(mark: MessageWords.Mark, name: String, image: String)] = [
        (.bold,"Bold","bold"),(.italic,"Italic","italic"),(.strike,"Strikethrough","strikethrough"),
        (.code,"Code","chevron.left.forwardslash.chevron.right")]
    // (.hidden,"Hide until tapped","eye.slash") comes once the Mac and Windows cover such words: until then they stand there openly.

    struct Change { let text: String; let chosen: NSRange; let on: Bool }

    /// Nil where the style would not be read as it is meant.
    static func change(_ mark: MessageWords.Mark, in text: String, at chosen: NSRange) -> Change? {
        let raw = Array(text.utf16)
        guard chosen.location != NSNotFound, chosen.length > 0, chosen.upperBound <= raw.count, let chosen = trimmed(chosen.location..<chosen.upperBound,raw) else { return nil }
        if let made = attempt(mark,raw,chosen) { return made }
        // Inside a word, or between digits, some signs are not read.
        let whole = word(chosen,text)
        return whole == chosen ? nil : attempt(mark,raw,whole)
    }

    private static func attempt(_ wanted: MessageWords.Mark, _ raw: [UInt16], _ chosen: Range<Int>) -> Change? {
        let places = MessageWords.places(String(decoding:raw,as:UTF16.self))
        var from = chosen.lowerBound, to = chosen.upperBound
        // The signs may have been marked together with their words.
        for place in places.reversed() {
            if (place.from...place.start).contains(from), (place.end...place.to).contains(to) { (from,to) = (place.start,place.end) }
            else if (place.from..<place.start).contains(from), to > place.start, to <= place.end { from = place.start }
            else if to > place.end, to <= place.to, from >= place.start, from < place.end { to = place.end }
        }
        func grow() {
            var again = true
            while again {
                again = false
                for place in places where place.from < to && from < place.to {
                    let inside = place.start <= from && to <= place.end, around = from <= place.from && place.to <= to
                    if !inside && !around { from = min(from,place.from); to = max(to,place.to); again = true }
                }
            }
        }
        grow()
        let code = places.first { ($0.mark == .code || $0.mark == .block) && $0.start <= from && to <= $0.end }
        if code != nil && wanted != .code { return nil }

        if let old = code ?? places.last(where:{ $0.mark == wanted && $0.start <= from && to <= $0.end }) {
            if old.mark == .block { from = old.start; to = old.end }
            var made = Array(raw[..<old.from]) + wrapped(raw[old.start..<from],old.mark)
            var middle = Array(raw[from..<to])
            if old.mark == .block { middle = trimmed(0..<middle.count,middle).map { Array(middle[$0]) } ?? middle }
            let start = made.count
            made += middle
            let end = made.count
            made += wrapped(raw[to..<old.end],old.mark) + raw[old.to...]
            let text = String(decoding:made,as:UTF16.self)
            guard old.mark == .code || old.mark == .block || same(raw,text),
                  !MessageWords.places(text).contains(where:{ $0.mark == old.mark && $0.start <= start && end <= $0.end }) else { return nil }
            return Change(text:text,chosen:NSRange(start..<end),on:true)
        }

        // Next to the same style or over it, the two become one.
        for place in places where place.mark == wanted && place.from <= to && from <= place.to { from = min(from,place.from); to = max(to,place.to) }
        grow()
        let mark = wanted == .code && raw[from..<to].contains(where:{ $0 == 10 || $0 == 96 }) ? MessageWords.Mark.block : wanted
        var inner = [UInt16]()
        let gone = places.filter { from <= $0.from && $0.to <= to && (wanted == .code || $0.mark == wanted) }.flatMap { [$0.from..<$0.start,$0.end..<$0.to] }
        for at in from..<to where !gone.contains(where:{ $0.contains(at) }) { inner.append(raw[at]) }
        let line: [UInt16] = mark == .block ? [10] : [], sign = Array(mark.rawValue.utf16)
        let start = from + sign.count + line.count, end = start + inner.count
        let text = String(decoding:Array(raw[..<from]) + sign + line + inner + line + sign + raw[to...],as:UTF16.self)
        guard same(raw,text), MessageWords.places(text).contains(where:{ $0.mark == mark && $0.start <= start && end <= $0.end }) else { return nil }
        return Change(text:text,chosen:NSRange(start..<end),on:false)
    }

    private static func space(_ unit: UInt16) -> Bool { Unicode.Scalar(unit)?.properties.isWhitespace ?? false }

    private static func trimmed(_ range: Range<Int>, _ raw: [UInt16]) -> Range<Int>? {
        guard let first = range.first(where:{ !space(raw[$0]) }), let last = range.last(where:{ !space(raw[$0]) }) else { return nil }
        return first..<(last + 1)
    }

    /// What is left of a style beside the words it was taken from.
    private static func wrapped(_ piece: ArraySlice<UInt16>, _ mark: MessageWords.Mark) -> [UInt16] {
        let raw = Array(piece), sign = Array(mark.rawValue.utf16)
        guard let core = trimmed(0..<raw.count,raw) else { return raw }
        return raw[..<core.lowerBound] + sign + raw[core] + sign + raw[core.upperBound...]
    }

    private static func word(_ range: Range<Int>, _ text: String) -> Range<Int> {
        guard let chosen = Range(NSRange(range),in:text) else { return range }
        func part(_ letter: Character) -> Bool { letter.isLetter || letter.isNumber }
        var from = chosen.lowerBound, to = chosen.upperBound
        while from > text.startIndex, part(text[from]), part(text[text.index(before:from)]) { from = text.index(before:from) }
        while to < text.endIndex, part(text[text.index(before:to)]), part(text[to]) { to = text.index(after:to) }
        let whole = NSRange(from..<to,in:text)
        return whole.location..<whole.upperBound
    }

    /// Only the look may change, never the words.
    private static func same(_ before: [UInt16], _ after: String) -> Bool {
        func words(_ text: String) -> String { MessageWords.read(text).plain.filter { !$0.isWhitespace } }
        return words(String(decoding:before,as:UTF16.self)) == words(after)
    }
}

/// The styles in the field one writes in: chosen in the menu for marked words, and seen there as they will look.
@MainActor final class StyledField {
    private var ink: UIColor?
    private var showing = false

    func menu(for field: UITextView) -> UIMenu? {
        guard field.isEditable, field.markedTextRange == nil, field.selectedRange.length > 0 else { return nil }
        let text = field.text ?? "", chosen = field.selectedRange
        let actions = TextStyles.offered.compactMap { style -> UIAction? in
            guard let change = TextStyles.change(style.mark,in:text,at:chosen) else { return nil }
            return UIAction(title:style.name,image:UIImage(systemName:style.image),state:change.on ? .on : .off) { [weak self, weak field] _ in
                guard let self, let field, field.text == text else { return }
                put(change,in:field)
            }
        }
        return actions.isEmpty ? nil : UIMenu(title:"Format",children:actions)
    }

    /// Only what differs is replaced, so that Undo takes back this step alone.
    private func put(_ change: TextStyles.Change, in field: UITextView) {
        let old = Array(field.text.utf16), new = Array(change.text.utf16)
        var first = 0, last = 0
        while first < min(old.count,new.count), old[first] == new[first] { first += 1 }
        while last < min(old.count,new.count) - first, old[old.count - 1 - last] == new[new.count - 1 - last] { last += 1 }
        // Never through the middle of an emoji.
        while first > 0, UTF16.isTrailSurrogate(first < old.count ? old[first] : 0) || UTF16.isTrailSurrogate(first < new.count ? new[first] : 0) { first -= 1 }
        while last > 0, UTF16.isTrailSurrogate(old[old.count - last]) { last -= 1 }
        guard let from = field.position(from:field.beginningOfDocument,offset:first),
              let to = field.position(from:field.beginningOfDocument,offset:old.count - last), let range = field.textRange(from:from,to:to) else { return }
        field.replace(range,withText:String(decoding:new[first..<(new.count - last)],as:UTF16.self))
        guard field.text == change.text else { return }
        field.selectedRange = change.chosen
        show(in:field)
    }

    /// [within]: while the text store is taking a change.
    func show(in field: UITextView, within: Bool = false) {
        // While Chinese is being written, the letters that aren't chosen yet are left alone. SwiftUI draws the rest anew
        // with each of them, so that keeps its look, but only in the store's own step.
        let open = field.markedTextRange.map { NSRange(location:field.offset(from:field.beginningOfDocument,to:$0.start),length:field.offset(from:$0.start,to:$0.end)) }
        guard !showing, open == nil || within else { return }
        showing = true
        defer { showing = false }
        let all = field.textStorage, places = MessageWords.places(all.string)
        if places.isEmpty && ink == nil { return }
        let color = ink ?? {
            // SwiftUI gives the color of the moment. The usual one has to follow light and dark.
            guard let now = field.textColor else { return .label }
            // Compared by value: two blacks of different color spaces aren't equal as objects.
            func parts(_ color: UIColor) -> [CGFloat] {
                var red = CGFloat(0), green = CGFloat(0), blue = CGFloat(0), alpha = CGFloat(0)
                color.resolvedColor(with:field.traitCollection).getRed(&red,green:&green,blue:&blue,alpha:&alpha)
                return [red,green,blue,alpha]
            }
            return zip(parts(now),parts(.label)).allSatisfy { abs($0 - $1) < 0.02 } ? .label : now
        }()
        ink = places.isEmpty && !within ? nil : color
        let base = UIFont.preferredFont(forTextStyle:.body,compatibleWith:field.traitCollection)
        let whole = NSRange(location:0,length:all.length)
        // The range that isn't chosen yet may be the one before this change, so everything behind its beginning waits.
        let free = open.map { [NSRange(location:0,length:min($0.location,whole.length))] } ?? [whole]
        if !within { all.beginEditing() }
        defer {
            if !within {
                all.endEditing()
                // What is written next doesn't take the look of what stands before it.
                field.typingAttributes = field.typingAttributes.filter { $0.key != .strikethroughStyle && $0.key != .backgroundColor }
                    .merging([.font:base,.foregroundColor:color]) { $1 }
            }
        }
        func each(_ range: Range<Int>, _ body: (NSRange) -> Void) {
            for part in free { if let here = part.intersection(NSRange(range)), here.length > 0 { body(here) } }
        }
        func plain(_ range: Range<Int>, _ color: UIColor) {
            each(range) { here in
                for key in [NSAttributedString.Key.strikethroughStyle,.backgroundColor] { all.removeAttribute(key,range:here) }
                all.addAttributes([.font:base,.foregroundColor:color],range:here)
            }
        }
        plain(0..<whole.length,color)
        for place in places {
            each(place.start..<place.end) { words in
                switch place.mark {
                case .bold, .italic:
                    let trait: UIFontDescriptor.SymbolicTraits = place.mark == .bold ? .traitBold : .traitItalic
                    all.enumerateAttribute(.font,in:words) { value, range, _ in
                        let font = value as? UIFont ?? base
                        guard let look = font.fontDescriptor.withSymbolicTraits(font.fontDescriptor.symbolicTraits.union(trait)) else { return }
                        all.addAttribute(.font,value:UIFont(descriptor:look,size:font.pointSize),range:range)
                    }
                case .strike: all.addAttribute(.strikethroughStyle,value:NSUnderlineStyle.single.rawValue,range:words)
                case .hidden: all.addAttribute(.backgroundColor,value:UIColor.systemGray.withAlphaComponent(0.35),range:words)
                case .code, .block:
                    all.addAttributes([.font:UIFont.monospacedSystemFont(ofSize:base.pointSize * 0.94,weight:.regular),.backgroundColor:UIColor.systemGray.withAlphaComponent(0.16)],range:words)
                }
            }
        }
        for place in places { plain(place.from..<place.start,color.withAlphaComponent(0.35)); plain(place.end..<place.to,color.withAlphaComponent(0.35)) }
    }
}
