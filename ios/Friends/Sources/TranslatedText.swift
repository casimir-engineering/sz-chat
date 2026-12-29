import SwiftUI

/// What a message says, in the reader's language where there is a translation.
struct TranslatedText: View {
    let item: JSON
    let text: String
    /// The person switched this message back to how it was written.
    let original: Bool
    /// The whole chat is being translated: what the bar at the top says isn't said again under each message.
    let whole: Bool
    /// Takes the room that the time needs at the end of the last line.
    var tail: Text?
    let tap: (TranslationLine.Tap) -> Void
    @State private var slow = false
    /// It came while this was on screen, and its words were held back until now.
    @State private var held = false

    var body: some View {
        let ready = Translation.words(item)
        let both = item.object("translation").flag("uncertain")
        let new = item.object("translation").flag("new")
        let waiting = whole && item.object("translation").text("state") == "waiting"
        if new && !original {
            // Grey lines as long as the words that are coming.
            Text(verbatim:MessageWords.read(text).masked).redacted(reason:.placeholder).modifier(Shimmer(active:true)).allowsHitTesting(false)
                .accessibilityLabel("Translating…").onAppear { held = true }
        } else if ready == nil || original || both {
            MessageText(raw:text,item:item.text("item_id"),places:MessagePlace.all(item),tail:tail).modifier(Shimmer(active:waiting))
                .task(id:waiting) {
                    slow = false
                    guard waiting else { return }
                    if !held { try? await Task.sleep(for:.seconds(5)) }
                    guard !Task.isCancelled else { return }
                    slow = true
                    Translation.shared.isSlow()
                }
        }
        if let ready, both || !original {
            if both { Divider() }
            MessageText(raw:ready,item:item.text("item_id"),places:MessagePlace.all(item.object("translation")),tail:tail).modifier(FadesIn(active:held))
        }
        TranslationLine(translation:waiting && slow ? item.object("translation").merging(["asked":true]) { _,new in new } : item.object("translation"),
                        original:original,quiet:whole,tap:tap)
    }
}

/// Words that take the place of the grey lines.
private struct FadesIn: ViewModifier {
    let active: Bool
    @State private var there = false
    func body(content: Content) -> some View {
        content.opacity(active && !there ? 0 : 1).onAppear { withAnimation(.easeOut(duration:0.25)) { there = true } }
    }
}

/// Words that are about to change.
private struct Shimmer: ViewModifier {
    let active: Bool
    @Environment(\.accessibilityReduceMotion) private var reduced
    @State private var passed = false

    func body(content: Content) -> some View {
        if active && !reduced {
            content.mask {
                LinearGradient(colors:[.black,.black.opacity(0.35),.black],
                               startPoint:UnitPoint(x:passed ? 1 : -1,y:0.5),endPoint:UnitPoint(x:passed ? 2 : 0,y:0.5))
            }
            .onAppear { withAnimation(.linear(duration:1.3).repeatForever(autoreverses:false)) { passed = true } }
            .onDisappear { passed = false }
        } else { content.opacity(active ? 0.6 : 1) }
    }
}

/// The translations a quote on the same page can show.
struct TranslatedQuotes {
    private var byID = [String:String]()
    private var byWords = [String:String]()

    /// `originals` are the messages somebody switched back.
    init(_ items: [JSON], originals: Set<String>) {
        for item in items {
            let id = item.text("item_id")
            guard !originals.contains(id), !item.object("translation").flag("uncertain"), let words = Translation.words(item) else { continue }
            // A quote of a voice message says only that it is one.
            let written = MessageContent(item).body
            guard !written.isEmpty else { continue }
            byID[id] = words
            byWords[Draft.excerpt(written)] = words
        }
    }

    func words(of id: String?, _ text: String) -> String? { (id.flatMap { byID[$0] } ?? byWords[text]).map(Draft.excerpt) }

    /// What the quote in a message says in the reader's language; nil where it stays as it was written.
    func words(in item: JSON) -> String? {
        let quote = MessageContent(item).quote
        guard !quote.isEmpty, !item.object("translation").flag("uncertain") else { return nil }
        return words(of:item.object("quote").text("item_id").nonempty,quote) ?? (Translation.quote(item) ?? item.text("quote_translation").nonempty.map { MessageWords.keep($0,like:quote,cut:true) }).map(Draft.excerpt)
    }
}
