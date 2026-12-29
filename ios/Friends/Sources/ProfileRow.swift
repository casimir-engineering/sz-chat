import SwiftUI

/// Under the person's own picture: change it, show the code friends scan, change the name.
struct ProfileRow: View {
    let named: Bool
    var picture: (() -> Void)?
    var code: (() -> Void)?
    var name: (() -> Void)?

    var body: some View {
        // Three beside each other, or below each other where large text needs the room.
        ViewThatFits(in:.horizontal) {
            HStack(spacing:8) { buttons }
            VStack(spacing:8) { buttons }
        }
    }

    @ViewBuilder private var buttons: some View {
        button("Change picture","camera",picture)
        button("Show QR code","qrcode",code,main:true)
        if named { button("Edit name","pencil",name) } else { button("Set name","pencil",name) }
    }

    private func button(_ words: StaticString, _ sign: String, _ act: (() -> Void)?, main: Bool = false) -> some View {
        Button { act?() } label: {
            VStack(spacing:6) {
                Image(systemName:sign).shown().font(.system(size:20)).frame(height:24)
                Words(words).font(.footnote.weight(.medium)).lineLimit(1).fixedSize()
            }
            .padding(.horizontal,6).padding(.vertical,11).frame(maxWidth:.infinity)
            .foregroundStyle(main ? AnyShapeStyle(.white) : AnyShapeStyle(.primary))
            .background(main ? AnyShapeStyle(.tint) : AnyShapeStyle(Color(uiColor:.secondarySystemGroupedBackground)),in:RoundedRectangle(cornerRadius:16))
            .contentShape(RoundedRectangle(cornerRadius:16))
        }
        .markable("\(words)")
        .buttonStyle(.plain).disabled(act == nil).opacity(act == nil ? 0.5 : 1)
    }
}
