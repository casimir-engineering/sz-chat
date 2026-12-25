import SwiftUI

/// Asks which language is spoken in a voice message.
struct SpokenLanguage: View {
    let known: [String]
    /// Those that need no download.
    let here: [String]
    let choose: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""

    var body: some View {
        NavigationStack {
            List {
                let shown = known.filter { PickMatch.matches(query,Translation.name($0)) }
                PickSearch(query:$query,count:known.count)
                if shown.isEmpty { NothingFound() }
                ForEach(shown,id:\.self) { language in
                    Button { choose(language) } label: {
                        HStack {
                            Text(verbatim:Translation.name(language)).shown().foregroundStyle(Color.primary)
                            Spacer()
                            if !here.contains(language) { Words("Download").foregroundStyle(Color.secondary) }
                        }.contentShape(Rectangle())
                    }.buttonStyle(.plain)
                }
            }
            .screen("Which language is spoken?").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() } } }
        }
        .presentationDetents([.medium,.large])
    }
}
