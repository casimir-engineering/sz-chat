import SwiftUI

/// What was new in a chat when it was opened.
@MainActor
final class FirstNew {
    private var count: Int?
    /// The first of them, once it is known.
    private(set) var item: String?
    /// Some of them aren’t on this page yet.
    private(set) var needsEarlier = false { didSet { if needsEarlier { searched = true } } }
    /// Earlier pages were needed for it, so the end must not be seen before the list stands at it.
    private(set) var searched = false

    private static func counts(_ item: JSON) -> Bool {
        item.text("direction") == "in" && ["message","transfer"].contains(item.text("kind"))
    }

    /// The count is taken before the chat is opened, which marks it as read.
    func find(_ items: [JSON], earlier: Bool, new: @autoclosure () -> Int) -> String? {
        if count == nil { count = new() }
        guard let count, count > 0, item == nil, !items.isEmpty else { return item }
        let coming = items.filter(Self.counts)
        if coming.count >= count { item = coming[coming.count - count].text("item_id") }
        else if !earlier { item = coming.first?.text("item_id") }
        // So many would be too much to go through, and the page would stay empty meanwhile: the chat opens at its end.
        if item == nil, count > 400 { give() } else { needsEarlier = item == nil && !coming.isEmpty }
        return item
    }

    /// Too many to go through: the chat opens at its end.
    func give() { count = 0; needsEarlier = false }

    /// How many came in after a message.
    static func after(_ id: String, _ items: [JSON]) -> Int {
        guard let place = items.lastIndex(where:{ $0.text("item_id") == id }) else { return 0 }
        return items[(place + 1)...].count(where:counts)
    }
}

struct NewMessagesLine: View {
    @AppStorage(ChatBackground.key) private var background = ""
    var body: some View {
        HStack(spacing:10) {
            Rectangle().frame(height:1).opacity(0.35)
            Words("New messages").font(.footnote.weight(.semibold)).fixedSize()
                .padding(.horizontal,ChatBackground.isPhoto(background) ? 10 : 0).padding(.vertical,ChatBackground.isPhoto(background) ? 4 : 0)
                .background { if ChatBackground.isPhoto(background) { Capsule().fill(.regularMaterial).shown() } }
            Rectangle().frame(height:1).opacity(0.35)
        }.foregroundStyle(.tint).padding(.vertical,4).accessibilityElement(children:.combine)
    }
}

/// Back to the newest message, with the number of those that weren’t seen.
struct ToNewest: View {
    let new: Int
    let go: () -> Void
    var body: some View {
        Button(action:go) {
            Image(systemName:"chevron.down").shown().font(.body.weight(.semibold)).frame(width:44,height:44)
                .background(.regularMaterial,in:Circle())
                .overlay(alignment:.top) {
                    if new > 0 {
                        Text(new > 99 ? "99+" : String(new)).font(.caption2.weight(.bold)).foregroundStyle(.white)
                            .padding(.horizontal,6).padding(.vertical,2).background(Color.accentColor,in:Capsule()).offset(y:-9)
                    }
                }
        }
        .accessibilityLabel("Newest messages").accessibilityValue(new > 0 ? "\(new) new" : "")
        .padding(.trailing,12).padding(.bottom,10)
    }
}
