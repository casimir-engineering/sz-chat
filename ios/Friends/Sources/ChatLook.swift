import SwiftUI

/// How messages look, as chosen in Appearance.
enum ChatLook {
    static let size = "messageSize", corners = "messageCorners", pattern = "chatPattern", city = "sunsetCity"
    static let sizes = 12.0...24.0, radii = 4.0...22.0

    /// Grows with the text size of the iPhone, as the rest of the app does.
    static func font(_ size: Double) -> Font { size == 17 ? .body : .system(size:UIFontMetrics(forTextStyle:.body).scaledValue(for:size)) }
}

struct ChatPattern: View {
    @AppStorage(ChatLook.pattern) private var on = true
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        if on {
            GeometryReader { space in
                Image("ChatPattern").resizable().scaledToFill().frame(width:space.size.width,height:space.size.height).clipped()
                    .foregroundStyle(scheme == .dark ? Color.white.opacity(0.045) : Color.black.opacity(0.085))
            }.accessibilityHidden(true).allowsHitTesting(false)
        }
    }
}

/// Below the choice of day and night.
struct MessageLook: View {
    @AppStorage(ChatLook.size) private var size = 17.0
    @AppStorage(ChatLook.corners) private var corners = 16.0
    @AppStorage(ChatLook.pattern) private var pattern = true

    var body: some View {
        Section {
            slider("Message text size",$size,ChatLook.sizes)
            slider("Message corners",$corners,ChatLook.radii)
            Toggle(words:"Wallpaper pattern",isOn:$pattern)
        }
    }

    private func slider(_ name: StaticString, _ value: Binding<Double>, _ range: ClosedRange<Double>) -> some View {
        VStack(alignment:.leading,spacing:4) {
            HStack {
                Words(name)
                Spacer()
                Text(verbatim:String(Int(value.wrappedValue))).shown().foregroundStyle(.secondary).monospacedDigit()
            }.accessibilityHidden(true)
            Slider(value:value,in:range,step:1).accessibilityLabel(Text(verbatim:"\(name)"))
        }
    }
}

struct SunsetCity: View {
    @AppStorage(ChatLook.city) private var chosen = ""
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""

    var body: some View {
        let found = City.places.filter { PickMatch.matches(query,$0.name) }
        List {
            if query.isEmpty { row("Phone time zone · " + City.resolve(.current).name,"") }
            ForEach(found,id:\.name) { row($0.name,$0.name) }
            if found.isEmpty { NothingFound() }
        }
        .searchable(text:$query,placement:.navigationBarDrawer(displayMode:.always),prompt:"Search cities")
        .screen("Sunset city").navigationBarTitleDisplayMode(.inline)
    }

    private func row(_ label: String, _ city: String) -> some View {
        Button { chosen = city; dismiss() } label: {
            HStack {
                Text(verbatim:label).foregroundStyle(Color.primary)
                Spacer()
                if chosen == city { Image(systemName:"checkmark").shown().bold() }
            }
        }.accessibilityAddTraits(chosen == city ? .isSelected : [])
    }
}
