import SwiftUI

/// The buttons under the name of a person or group: as wide as each other, the sign above its word.
struct InfoButton: ButtonStyle {
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label.labelStyle(Tall())
            .frame(maxWidth:.infinity,minHeight:58)
            .background(Color(uiColor:.secondarySystemGroupedBackground),in:RoundedRectangle(cornerRadius:16,style:.continuous))
            .contentShape(Rectangle())
            .foregroundStyle(.tint)
            .opacity(configuration.isPressed || !enabled ? 0.5 : 1)
            // Three of them share one row: past this size their words no longer fit.
            .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
    }

    private struct Tall: LabelStyle {
        func makeBody(configuration: Configuration) -> some View {
            VStack(spacing:4) {
                configuration.icon.font(.title3).frame(height:28)
                configuration.title.font(.caption2).lineLimit(1).minimumScaleFactor(0.7)
            }.padding(.horizontal,4).padding(.vertical,6)
        }
    }
}

extension View {
    /// Picture, name and buttons lie on the page itself, not on a card.
    func infoHeader() -> some View {
        frame(maxWidth:.infinity).listRowInsets(EdgeInsets()).listRowBackground(Color.clear)
    }
}
