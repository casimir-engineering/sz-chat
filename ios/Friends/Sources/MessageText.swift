import SwiftUI

extension MessageWords.Part {
    /// How it is drawn. [covered]: what is hidden wasn’t shown yet; a tap on it leads to [show].
    func styled(covered: Bool, show: URL?) -> AttributedString {
        let shown = covered ? masked : text
        guard !marks.isEmpty || !links.isEmpty else { return AttributedString(shown) }
        // Other signs can be shorter, so every place is looked up once.
        let cuts = Set([0,text.utf16.count] + marks.flatMap { [$0.start,$0.end] } + links.flatMap { [$0.start,$0.end] }).sorted()
        let units = Array(text.utf16)
        var all = AttributedString()
        // Those that go on at this place. Looking through all of them for every piece would take long in a long message.
        let sorted = marks.sorted { $0.start < $1.start }
        var marks = [MessageWords.Marked](), next = 0, link = 0
        for (from,to) in zip(cuts,cuts.dropFirst()) where from < to {
            marks.removeAll { $0.end <= from }
            while next < sorted.count, sorted[next].start <= from { if sorted[next].end > from { marks.append(sorted[next]) }; next += 1 }
            while link < links.count, links[link].end <= from { link += 1 }
            func here(_ start: Int, _ end: Int) -> Bool { start <= from && to <= end }
            let words = String(decoding:units[from..<to],as:UTF16.self)
            if covered, marks.contains(where:{ $0.mark == .hidden && here($0.start,$0.end) }) {
                var piece = AttributedString(MessageWords.mask(words,[0..<(to - from)]))
                piece.foregroundColor = Color.secondary
                piece.link = show
                all += piece
                continue
            }
            var piece = AttributedString(words)
            let kinds = Set(marks.filter { here($0.start,$0.end) }.map(\.mark))
            var look: InlinePresentationIntent = []
            if kinds.contains(.bold) { look.insert(.stronglyEmphasized) }
            if kinds.contains(.italic) { look.insert(.emphasized) }
            if kinds.contains(.strike) { look.insert(.strikethrough) }
            if kinds.contains(.code) { look.insert(.code); piece.backgroundColor = Color.primary.opacity(0.1) }
            if !look.isEmpty { piece.inlinePresentationIntent = look }
            if link < links.count, case let link = links[link], here(link.start,link.end) {
                piece.link = link.tap
                piece.underlineStyle = .single
            }
            all += piece
        }
        return all
    }
}

extension MessageWords {
    /// One line elsewhere, as it is shown and as it is read aloud.
    static func line(_ raw: String, hides: Bool = true, _ change: (String) -> String = { $0 }) -> Text {
        guard hides else { return Text(verbatim:change(preview(raw,hides:false))) }
        let shown = Text(verbatim:change(preview(raw))), spoken = change(preview(raw,spoken:true))
        return hiding(raw) || isWhole(raw) ? shown.accessibilityLabel(Text(verbatim:spoken)) : shown
    }
}

/// The messages whose hidden words were shown, until the app is closed.
@MainActor final class ShownWords: ObservableObject {
    static let shared = ShownWords()
    @Published private(set) var items = Set<String>()

    static func address(_ item: String) -> URL? {
        var place = URLComponents()
        place.scheme = "szchat-show"
        place.host = "words"
        place.queryItems = [URLQueryItem(name:"item",value:item)]
        return place.url
    }
    func show(_ item: String) { items.insert(item) }
}

extension AgentHands {
    /// What the agent reads of a message: hidden words only once the person has seen them.
    func told(_ raw: String, _ item: String) -> String { ShownWords.shared.items.contains(item) ? raw : MessageWords.withheld(raw) }
}

private struct HidesWords: EnvironmentKey { static let defaultValue = true }
extension EnvironmentValues {
    /// Whether || hides words in this chat.
    var hidesWords: Bool { get { self[HidesWords.self] } set { self[HidesWords.self] = newValue } }
}

/// The words of a message.
struct MessageText: View {
    let raw: String
    let item: String
    var places = [MessagePlace]()
    /// Takes the room that the time needs at the end of the last line.
    var tail: Text?
    @Environment(\.hidesWords) private var hides
    @ObservedObject private var shown = ShownWords.shared

    /// Whether the last thing in it is a line that goes on to the right, where the time can stand.
    static func endsInLine(_ raw: String) -> Bool {
        guard let last = MessageWords.read(raw).parts.last, !last.block else { return false }
        return !last.text.unicodeScalars.contains { (0x590...0x8ff).contains($0.value) || (0xfb1d...0xfefc).contains($0.value) }
    }

    var body: some View {
        let words = MessageWords.read(raw,hides:hides).with(places)
        let covered = words.hides && !shown.items.contains(item)
        Group {
        if words.parts.count == 1, !words.parts[0].block { line(words.parts[0],covered,last:true) }
        else {
            VStack(alignment:.leading,spacing:4) {
                ForEach(words.parts.indices,id:\.self) { at in
                    if words.parts[at].block, !covered || words.parts[at].hidden.isEmpty { CodeBlock(text:words.parts[at].text) }
                    else { line(words.parts[at],covered,last:at == words.parts.count - 1) }
                }
            }
        }
        }
        .backgroundPreferenceValue(Text.LayoutKey.self) { drawn in
            if !places.isEmpty { GeometryReader { page in HeldPlaces(spots:HeldPlaces.spots(drawn,page)) }.accessibilityHidden(true) }
        }
        .accessibilityActions { if covered { Button(words:"Show hidden text") { shown.show(item) } } }
    }

    private func line(_ part: MessageWords.Part, _ covered: Bool, last: Bool) -> Text {
        let covered = covered && !part.hidden.isEmpty, plain = drawn(part,part.styled(covered:covered,show:ShownWords.address(item)))
        // One label for all of it: a text put together from a piece for each hidden part ends the app when there are many hundreds.
        let text = covered ? plain.accessibilityLabel(Text(verbatim:part.spoken)) : plain
        return last ? tail.map { text + $0 } ?? text : text
    }

    /// A finger can be held on the first places. More pieces than that would make the chat slow, and all can be tapped.
    private func drawn(_ part: MessageWords.Part, _ words: AttributedString) -> Text {
        let places = part.links.filter { $0.place != nil }.prefix(30)
        guard !places.isEmpty else { return Text(words) }
        var all = Text(verbatim:""), at = words.startIndex, next = places.startIndex
        for run in words.runs[\.link] {
            // One that is hidden has another address.
            guard let link = run.0 else { continue }
            guard let known = places[next...].firstIndex(where:{ $0.tap == link }), let place = places[known].place else { continue }
            all = all + Text(AttributedString(words[at..<run.1.lowerBound])) + Text(AttributedString(words[run.1])).customAttribute(place)
            at = run.1.upperBound
            next = places.index(after:known)
            if next == places.endIndex { break }
        }
        return all + Text(AttributedString(words[at...]))
    }
}

/// Code that stands by itself. Its heading and frame say so.
private struct CodeBlock: View {
    let text: String
    @State private var copied = false

    var body: some View {
        VStack(alignment:.leading,spacing:4) {
            HStack {
                Words("Code").font(.caption.weight(.semibold))
                Spacer(minLength:20)
                Button { MessageClipboard.copy(text); copied = true } label: {
                    Image(systemName:copied ? "checkmark" : "doc.on.doc").shown().font(.caption).padding(6).contentShape(Rectangle()).padding(-6)
                }.buttonStyle(.plain).foregroundStyle(.tint).accessibilityLabel("Copy code").keepsTaps()
            }
            Text(verbatim:text).font(.footnote.monospaced())
        }
        .fixedSize(horizontal:false,vertical:true)
        .padding(.leading,11).padding(.trailing,9).padding(.vertical,7)
        .background(Color.primary.opacity(0.07))
        .overlay(alignment:.leading) { Rectangle().fill(.tint).frame(width:3) }
        .clipShape(RoundedRectangle(cornerRadius:6)).padding(.vertical,2)
        .task(id:copied) { if copied { try? await Task.sleep(for:.seconds(1.5)); copied = false } }
    }
}

/// How large to draw a message of one to three emoji and nothing else, or nil for any other. The same on every device.
enum LargeEmoji {
    static func size(_ raw: String) -> CGFloat? {
        guard raw.utf16.count <= 100 else { return nil }
        let all = raw.filter { !$0.isWhitespace }
        guard (1...3).contains(all.count), all.allSatisfy(counts) else { return nil }
        return UIFontMetrics(forTextStyle:.body).scaledValue(for:[46,38,30][all.count - 1])
    }

    private static func counts(_ letter: Character) -> Bool {
        guard let first = letter.unicodeScalars.first, first.properties.isEmoji, !"©®™".unicodeScalars.contains(first) else { return false }
        // Digits, # and * are only signs, unless they stand on a key.
        return first.value > 127 || letter.unicodeScalars.contains("\u{20e3}")
    }

    /// As it is drawn: a heart that came without the sign for its colors is red as well.
    static func colored(_ raw: String) -> String {
        raw.trimmingCharacters(in:.whitespacesAndNewlines).map { letter in
            guard letter.unicodeScalars.count == 1, counts(letter), letter.unicodeScalars.first?.properties.isEmojiPresentation == false else { return String(letter) }
            return String(letter) + "\u{fe0f}"
        }.joined()
            // Several line breaks in a row count as one, or the message would grow many screens high.
            .replacingOccurrences(of:"\\s*\\R\\s*",with:"\n",options:.regularExpression)
    }
}

/// The words of one message, to choose a part of them.
struct CopyPart: View {
    struct Source: Identifiable { let id = UUID(); let text: String }
    let text: String
    @Environment(\.dismiss) private var dismiss
    @State private var chosen = ""

    var body: some View {
        NavigationStack {
            Selecting(text:text,chosen:$chosen)
                .screen("Copy part").navigationBarTitleDisplayMode(.inline)
                .safeAreaInset(edge:.top) {
                    Words("Hold a word, then drag the ends.").font(.footnote).foregroundStyle(.secondary).padding(.top,8)
                }
                .toolbar {
                    ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() } }
                    ToolbarItem(placement:.confirmationAction) {
                        Button(words:"Copy") { MessageClipboard.copy(chosen); dismiss() }
                            .disabled(chosen.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty)
                    }
                    ToolbarItem(placement:.bottomBar) {
                        let place = MessagePlace.chosen(chosen)
                        Button(words:"Open in maps") { place?.open(); dismiss() }.disabled(place == nil)
                    }
                }
        }.presentationDetents([.medium,.large])
    }

    private struct Selecting: UIViewRepresentable {
        let text: String
        @Binding var chosen: String
        func makeCoordinator() -> Coordinator { Coordinator(self) }
        func makeUIView(context: Context) -> UITextView {
            let view = UITextView()
            view.isEditable = false
            view.isSelectable = true
            view.dataDetectorTypes = []
            view.backgroundColor = .clear
            view.font = .preferredFont(forTextStyle:.body)
            view.adjustsFontForContentSizeCategory = true
            view.textContainerInset = UIEdgeInsets(top:14,left:14,bottom:24,right:14)
            view.text = text
            view.delegate = context.coordinator
            return view
        }
        func updateUIView(_ view: UITextView, context: Context) { context.coordinator.page = self }
        final class Coordinator: NSObject, UITextViewDelegate {
            var page: Selecting
            init(_ page: Selecting) { self.page = page }
            func textViewDidChangeSelection(_ view: UITextView) {
                let part = view.selectedTextRange.flatMap(view.text(in:)) ?? ""
                DispatchQueue.main.async { if self.page.chosen != part { self.page.chosen = part } }
            }
        }
    }
}
