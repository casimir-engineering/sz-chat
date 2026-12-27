import SwiftUI

/// The work of others that SZ Chat is built from, with the license of each. The file comes with the library.
struct Licenses: View {
    struct Entry: Identifiable {
        let id: Int
        let name: String
        let license: String
        let text: String
    }
    static let entries = read()
    @State private var query = ""

    var body: some View {
        let shown = Self.entries.filter { PickMatch.matches(query,$0.name) }
        List {
            Section { Words("SZ Chat is built with the work of these projects.") }
            Section {
                PickSearch(query:$query,count:Self.entries.count)
                ForEach(shown) { one in
                    NavigationLink { page(one) } label: {
                        VStack(alignment:.leading,spacing:2) {
                            Text(verbatim:one.name).shown()
                            if !one.license.isEmpty { Text(verbatim:one.license).shown().font(.footnote).foregroundStyle(.secondary) }
                        }
                    }
                }
                if shown.isEmpty { NothingFound() }
            }
        }.screen("Licenses").navigationBarTitleDisplayMode(.inline)
    }

    private func page(_ one: Entry) -> some View {
        ScrollView {
            Text(verbatim:one.text).shown().font(.footnote).textSelection(.enabled)
                .frame(maxWidth:.infinity,alignment:.leading).padding(20)
        }.screen("Licenses").navigationBarTitleDisplayMode(.inline)
    }

    /// The name of the license, without what is said about it.
    private static func license(_ head: ArraySlice<String>) -> String {
        if let line = head.first(where:{ $0.hasPrefix("License: ") }) { return String(line.dropFirst(9)) }
        if let line = head.first(where:{ $0.contains("Creative Commons") }) { return line }
        guard let line = head.first(where:{ $0.contains("License") }) else { return "" }
        return line.components(separatedBy:" (")[0].components(separatedBy:", ")[0]
    }

    /// Two empty lines stand between the entries: the name, a link, the license and its text. `licenses.py` adds the
    /// packages of the library in the same form.
    private static func read() -> [Entry] {
        guard let file = Bundle.main.url(forResource:"ACKNOWLEDGEMENTS",withExtension:"txt"),
              let all = try? String(contentsOf:file,encoding:.utf8) else { return [] }
        return all.components(separatedBy:"\n\n\n").dropFirst().enumerated().compactMap { at, part in
            let text = part.trimmingCharacters(in:.newlines)
            let head = text.components(separatedBy:"\n").prefix { !$0.isEmpty }
            guard let name = head.first, !name.isEmpty else { return nil }
            return Entry(id:at,name:name,license:license(head.dropFirst()),text:text)
        }
    }
}
