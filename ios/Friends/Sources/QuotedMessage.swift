import SwiftUI

/// What a tap on quoted words does.
struct QuoteTaps {
    let show: (String) -> Void
    /// Finds the message where the answer doesn’t name it.
    let find: (JSON) async -> String?
    /// What one can do with the answer.
    let menu: (JSON) -> UIMenu?
}

/// The words somebody answered. A tap goes to the message they are from, or opens the menu of the answer where it isn’t clear which one that is.
struct QuotedWords: View {
    let item: JSON
    let sender: String
    let words: String
    let taps: QuoteTaps
    @State private var looking = false
    @State private var place = QuoteMenu.Holder()

    var body: some View {
        Button(action:tap) { QuotedText(sender:sender,text:words).contentShape(Rectangle()) }
            .buttonStyle(.plain).accessibilityHint("Shows the message")
            .accessibilityAction(named:Text(verbatim:"Message options"),options)
            .background { QuoteMenu(holder:place).accessibilityHidden(true) }
            .keepsTaps()
    }

    private func options() { if let menu = taps.menu(item) { place.view?.open(menu) } }

    private func tap() {
        if let named = item.object("quote").text("item_id").nonempty { taps.show(named); return }
        guard !looking else { return }
        looking = true
        Task {
            let found = await taps.find(item)
            looking = false
            if let found { taps.show(found) } else { options() }
        }
    }
}

/// Opens a menu without a long press, at the place it stands behind.
private struct QuoteMenu: UIViewRepresentable {
    final class Holder { weak var view: Place? }
    let holder: Holder
    func makeUIView(context: Context) -> Place { Place() }
    func updateUIView(_ view: Place, context: Context) { holder.view = view }

    final class Place: UIView, UIEditMenuInteractionDelegate {
        private let button = UIButton(type:.custom)
        private var rows: UIMenu?
        private lazy var bar = UIEditMenuInteraction(delegate:self)

        init() {
            super.init(frame:.zero)
            button.showsMenuAsPrimaryAction = true
            button.autoresizingMask = [.flexibleWidth,.flexibleHeight]
            addSubview(button)
        }
        required init?(coder: NSCoder) { nil }

        /// Fingers are for what is in front of it.
        override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? { nil }

        func open(_ menu: UIMenu) {
            guard window != nil else { return }
            if #available(iOS 17.4, *) {
                button.menu = menu
                button.performPrimaryAction()
            } else {
                if bar.view == nil { addInteraction(bar) }
                rows = menu
                bar.presentEditMenu(with:UIEditMenuConfiguration(identifier:nil,sourcePoint:CGPoint(x:bounds.midX,y:bounds.minY)))
            }
        }

        func editMenuInteraction(_ interaction: UIEditMenuInteraction, menuFor configuration: UIEditMenuConfiguration, suggestedActions: [UIMenuElement]) -> UIMenu? { rows }
    }
}

/// Finds the message somebody answered where the answer doesn’t name it: other apps give only its words and who wrote it.
struct QuotedMessages {
    let chat: String
    /// The messages loaded, oldest first.
    let rows: [JSON]
    /// There are earlier ones.
    let more: Bool
    /// The other person in a chat of two.
    let title: String
    let core: Friends

    /// So many messages before an answer, and not longer ago than a day: there a photo that it only calls “Photo” is looked for.
    private static let near = 25, day = 86_400_000
    /// Words of this length are hardly the same by accident.
    private static let long = 12
    private static let you = "You"

    /// What an answer calls a message without words. Linked apps write it in their own language.
    private static let wordless = [
        "photo":["photo","picture","image","图片","圖片","照片","相片"],
        "video":["video","视频","視頻","影片"],
        "voice":["voice","voice message","语音","語音","语音消息"],
        "sticker":["sticker","动画表情","動畫表情","表情","貼圖"],
    ]

    /// Nil unless exactly one message clearly fits.
    @MainActor func find(_ answer: JSON) async -> String? {
        let message = MessageContent(answer), words = Self.line(message.quote)
        guard !words.isEmpty, let at = rows.firstIndex(where:{ $0.text("item_id") == answer.text("item_id") }) else { return nil }
        let author = Author(message.quoted,rows,title)
        // Without the sign or bracket before it: “📷 Photo”, “[Photo]”.
        var name = Substring(words).drop { !$0.isLetter && !$0.isNumber }
        while let last = name.last, " ]】".contains(last) { name.removeLast() }
        let said = name.lowercased()
        if let kind = Self.wordless.first(where:{ $0.value.contains(said) })?.key { return near(kind,words,author,at) }
        return await search(words,author,at)
    }

    /// By its words, among all messages of the chat that are on this phone.
    @MainActor private func search(_ wanted: String, _ author: Author, _ at: Int) async -> String? {
        var query = Self.open(wanted).prefix(200)
        while query.utf16.count > 200 { query.removeLast() }
        var search = HistorySearch(conversation:chat,query:String(query),paged:core.supportsGroupSearch)
        // The answer itself, and what was written after it.
        let after = Set(rows[at...].map { $0.text("item_id") }), sent = Self.sent(rows[at])
        // Words found more often than four pages hold say too little.
        for _ in 0..<4 {
            guard let (token,fields) = search.begin(), let reply = try? await core.ask("search_messages",fields) else { return nil }
            search.finish(token,reply:reply)
            let fits = search.results.filter { hit in
                !after.contains(hit.id.message ?? "") && (sent <= 0 || hit.at <= sent) &&
                    (author.wrote(hit.sender) || !author.known && wanted.count >= Self.long) &&
                    Self.same(Self.line(hit.excerpt.map { $0.text("text") }.joined()),wanted)
            }
            if fits.count > 1 { return nil }
            if !search.more { return core.supportsGroupSearch || search.results.count < 50 ? fits.first?.id.message : nil }
        }
        return nil
    }

    /// The only one of its kind shortly before. Somebody can also have written the word itself.
    private func near(_ kind: String, _ word: String, _ author: Author, _ at: Int) -> String? {
        let sent = Self.sent(rows[at])
        let before = rows[..<at].reversed().filter { ["message","transfer"].contains($0.text("kind")) }
        let recent = before.prefix(Self.near).prefix { sent <= 0 || Self.sent($0) <= 0 || sent - Self.sent($0) <= Self.day }
        // There may be another one that isn’t loaded.
        if more && recent.count == before.count && recent.count < Self.near { return nil }
        let fits = recent.filter { row in
            let message = MessageContent(row)
            return author.wrote(Self.writer(row,title)) && ((message.sticker ? "sticker" : message.media) == kind || Self.line(message.body) == word)
        }
        return fits.count == 1 ? fits.first?.text("item_id").nonempty : nil
    }

    /// Who wrote the message, as far as this chat can tell. Another app has its own name for the person.
    private struct Author {
        private let name: String, own: Bool
        /// False for a name that nobody has in what is loaded: somebody whose messages are further back or gone, or the person.
        let known: Bool

        init(_ name: String, _ rows: [JSON], _ title: String) {
            self.name = name
            guard !name.isEmpty else { own = false; known = false; return }
            let you = QuotedMessages.you
            let other = name != you && (name == title || rows.contains { MessageContent($0).sender == name })
            own = name == you || rows.contains { row in
                let quote = row.object("quote")
                guard quote.text("sender") == name, let id = quote.text("item_id").nonempty else { return false }
                return rows.contains { $0.text("item_id") == id && $0.text("direction") == "out" }
            }
            known = own != other
        }

        /// Without any name it may be everybody.
        func wrote(_ writer: String) -> Bool {
            if name.isEmpty { return true }
            return known ? writer == (own ? QuotedMessages.you : name) : writer == QuotedMessages.you || writer == name
        }
    }

    private static func writer(_ row: JSON, _ title: String) -> String {
        row.text("direction") == "out" ? you : MessageContent(row).sender.nonempty ?? title
    }

    private static func sent(_ row: JSON) -> Int { (row["sent_ms"] as? NSNumber)?.intValue ?? 0 }

    private static func line(_ words: String) -> String {
        MessageWords.read(words).plain.split(whereSeparator:\.isWhitespace).joined(separator:" ")
    }

    /// Without the sign that its end is missing.
    private static func open(_ words: String) -> String {
        words.hasSuffix("…") ? String(words.dropLast()).trimmingCharacters(in:.whitespaces) : words
    }

    /// Either can be cut off at its end.
    private static func same(_ found: String, _ wanted: String) -> Bool {
        let a = open(found), b = open(wanted)
        guard !a.isEmpty, !b.isEmpty else { return false }
        return a == b || found.hasSuffix("…") && b.hasPrefix(a) || wanted.hasSuffix("…") && a.hasPrefix(b)
    }
}
