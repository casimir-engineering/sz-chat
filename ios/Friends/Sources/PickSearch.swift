import SwiftUI

/// The search field of every list a person picks from. Short lists don't need one.
struct PickSearch: View {
    @Binding var query: String
    /// All entries, not only the ones that match, so the field stays while typing.
    let count: Int
    var prompt: StaticString = "Search"

    static func needed(_ count: Int) -> Bool { count > 5 }

    var body: some View {
        if Self.needed(count) || !query.isEmpty {
            HStack(spacing:8) {
                Image(systemName:"magnifyingglass").shown().foregroundStyle(.secondary)
                TextField(ScreenCover.own(prompt),text:$query).autocorrectionDisabled().textInputAutocapitalization(.never)
                    .submitLabel(.search)
                if !query.isEmpty {
                    Button { query = "" } label: {
                        Image(systemName:"xmark.circle.fill").shown().foregroundStyle(.secondary)
                    }.buttonStyle(.borderless).accessibilityLabel("Clear search")
                }
            }
        }
    }
}

struct NothingFound: View {
    var body: some View { Words("Nothing found").foregroundStyle(.secondary) }
}

enum PickMatch {
    static func fold(_ value: String) -> String {
        value.folding(options:[.caseInsensitive,.diacriticInsensitive,.widthInsensitive],locale:.current)
    }

    /// Every typed word is somewhere in the entry, as it is written or, for Chinese, as it is spoken.
    static func matches(_ query: String, _ entry: String...) -> Bool {
        matches(query,folded:fold(entry.joined(separator:"\n")))
    }

    static func matches(_ query: String, folded entry: String) -> Bool {
        fold(query).split(whereSeparator:\.isWhitespace).allSatisfy { entry.contains($0) || SpokenNames.find($0,entry) }
    }

    /// Every typed word is written somewhere in the entry.
    static func written(_ query: String, _ entry: String) -> Bool {
        let entry = fold(entry)
        return fold(query).split(whereSeparator:\.isWhitespace).allSatisfy { entry.contains($0) }
    }
}
