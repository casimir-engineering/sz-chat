import SwiftUI

/// Unread first or newest first, for every list of chats.
struct SortButton: View {
    static let key = "unreadFirst"
    @AppStorage(Self.key) private var unreadFirst = false
    var body: some View {
        Button { unreadFirst.toggle() } label: {
            Label("Sort chats",systemImage:unreadFirst ? "arrow.up.arrow.down.circle.fill" : "arrow.up.arrow.down.circle").shown()
        }.accessibilityValue(unreadFirst ? "Unread first" : "Newest first")
    }
}

/// Says how the chats are sorted now, for a moment after it was changed.
struct SortWords: ViewModifier {
    @AppStorage(SortButton.key) private var unreadFirst = false
    @Environment(\.accessibilityReduceMotion) private var reduced
    @State private var shown = false
    @State private var turn = 0

    func body(content: Content) -> some View {
        content
            .overlay(alignment:.top) {
                if shown {
                    Text(unreadFirst ? "Unread first" : "Newest first").shown().font(.subheadline.weight(.semibold))
                        .padding(.horizontal,16).padding(.vertical,9).background(.regularMaterial,in:Capsule())
                        .padding(.top,10).transition(.opacity).allowsHitTesting(false).accessibilityHidden(true)
                }
            }
            .onChange(of:unreadFirst) { _,_ in
                withAnimation(reduced ? nil : .easeOut(duration:0.15)) { shown = true }
                turn += 1
            }
            .task(id:turn) {
                guard turn > 0 else { return }
                try? await Task.sleep(for:.seconds(1.4))
                guard !Task.isCancelled else { return }
                withAnimation(reduced ? nil : .easeOut(duration:0.25)) { shown = false }
            }
    }
}

enum ChatSort {
    /// New messages, a chat marked as unread, or somebody who waits for an answer.
    static func unread(_ row: JSON) -> Bool {
        (row["unread_count"] as? Int ?? 0) > 0 || row.flag("unread") || row.text("request_direction") == "incoming"
    }
}
