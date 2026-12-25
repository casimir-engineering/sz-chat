import SwiftUI

/// A row in the list of chats: a chat or a folder.
struct ChatLine<Picture: View, Title: View, Message: View, Signs: View>: View {
    let time: String
    /// What became of the newest message.
    var state = ""
    var pinned = false
    @ViewBuilder let picture: Picture
    /// The name and what stands right behind it.
    @ViewBuilder let title: Title
    @ViewBuilder let message: Message
    /// At the end of the message.
    @ViewBuilder let signs: Signs
    @ScaledMetric(relativeTo:.subheadline) private var small = 14.0

    static var picture: CGFloat { 60 }

    var body: some View {
        HStack(spacing:10) {
            picture
            VStack(alignment:.leading,spacing:2) {
                HStack(spacing:5) {
                    title
                    Spacer(minLength:4)
                    NewestState(state:state)
                    Text(verbatim:time).shown().font(.system(size:small)).foregroundStyle(.secondary).lineLimit(1).layoutPriority(1)
                }
                HStack(alignment:.top,spacing:6) {
                    message.font(.subheadline).lineLimit(2)
                    Spacer(minLength:0)
                    signs
                    if pinned { Image(systemName:"pin.fill").shown().font(.footnote).foregroundStyle(.tertiary).accessibilityLabel("Pinned") }
                }.frame(minHeight:38,alignment:.top)
            }
        }
    }
}

extension View {
    /// For each row of the list. A pinned one stands out a little.
    func chatLine(pinned: Bool) -> some View {
        listRowInsets(EdgeInsets(top:7,leading:12,bottom:7,trailing:14))
            .listRowBackground(pinned ? Color.primary.opacity(0.035) : Color.clear)
            .alignmentGuide(.listRowSeparatorLeading) { _ in 70 }
    }
}

/// What became of the newest message, if it is one’s own.
struct NewestState: View {
    let state: String
    var body: some View {
        switch state {
        case "waiting": sign("clock","Waiting").foregroundStyle(.secondary)
        case "sent": sign("checkmark","Sent").foregroundStyle(.tint)
        case "delivered": sign("checkmark","Delivered").foregroundStyle(.tint)
        case "read":
            ZStack(alignment:.leading) { sign("checkmark","Read"); Image(systemName:"checkmark").shown().font(.caption.weight(.semibold)).offset(x:5) }
                .padding(.trailing,5).foregroundStyle(.tint).accessibilityElement(children:.ignore).accessibilityLabel("Read")
        case "failed": sign("exclamationmark.circle.fill","Not delivered").foregroundStyle(.red)
        default: EmptyView()
        }
    }
    private func sign(_ name: String, _ says: LocalizedStringKey) -> some View {
        Image(systemName:name).shown().font(.caption.weight(.semibold)).accessibilityLabel(says)
    }
}
