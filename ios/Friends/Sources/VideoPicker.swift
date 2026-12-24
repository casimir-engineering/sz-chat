import SwiftUI

/// Whose video to show, where there are too many people for a menu.
struct VideoPicker: View {
    let sources: [VideoSource]
    let chosen: String
    let choose: (VideoSource) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""

    var body: some View {
        NavigationStack {
            List {
                let shown = sources.filter { PickMatch.matches(query,$0.label) }
                PickSearch(query:$query,count:sources.count)
                if shown.isEmpty { NothingFound() }
                ForEach(shown) { source in
                    Button { choose(source); dismiss() } label: {
                        HStack {
                            Image(systemName:source.kind == .screen ? "rectangle.on.rectangle" : "video.fill").shown().frame(width:30)
                            Text(verbatim:source.label).foregroundStyle(.primary)
                            Spacer()
                            if source.id == chosen { Image(systemName:"checkmark").shown() }
                        }.contentShape(Rectangle())
                    }.accessibilityAddTraits(source.id == chosen ? .isSelected : [])
                }
            }
            .screen("Choose video").navigationBarTitleDisplayMode(.inline)
            .toolbar { Button(words:"Cancel") { dismiss() } }
        }
    }
}
