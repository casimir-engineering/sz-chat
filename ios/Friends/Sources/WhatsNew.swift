import SwiftUI

/// What changed in the versions of the last days. The list is made from the notes of each version when the app is built.
struct WhatsNew {
    struct Version: Decodable, Identifiable {
        let build: Int
        let day: String
        let lines: [String]
        var id: Int { build }

        /// "0.5.0 (99) · 29 December"
        func title(_ version: String) -> String {
            let name = "\(version) (\(build))"
            guard let date = try? Date(day + "T12:00:00Z",strategy:.iso8601) else { return name }
            return name + " · " + date.formatted(.dateTime.day().month(.wide))
        }
    }

    static let versions: [Version] = {
        guard let file = Bundle.main.url(forResource:"whats-new",withExtension:"json"), let data = try? Data(contentsOf:file) else { return [] }
        return (try? JSONDecoder().decode([Version].self,from:data)) ?? []
    }()

    /// Newest first. What the offered version brings stands on top.
    struct List: View {
        let version: String
        var offered: (title: String, lines: [String])?

        var body: some View {
            if !versions.isEmpty || offered != nil {
                Section {
                    if let offered { Row(title:offered.title,lines:offered.lines).findable("What’s new") }
                    ForEach(versions) { one in
                        Row(title:one.title(version),lines:one.lines).findable("What’s new",first:offered == nil && one.id == versions.first?.id)
                    }
                } header: { Words("What’s new") }
            }
        }
    }

    private struct Row: View {
        let title: String
        let lines: [String]
        var body: some View {
            VStack(alignment:.leading,spacing:6) {
                Text(verbatim:title).shown().font(.headline).accessibilityAddTraits(.isHeader)
                ForEach(lines.indices,id:\.self) { at in
                    HStack(alignment:.firstTextBaseline,spacing:8) {
                        Text(verbatim:"•").shown().foregroundStyle(.secondary).accessibilityHidden(true)
                        Text(verbatim:lines[at]).shown().fixedSize(horizontal:false,vertical:true)
                    }.font(.subheadline)
                }
            }.padding(.vertical,4)
        }
    }
}
