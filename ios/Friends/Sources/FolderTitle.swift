import SwiftUI

/// A folder’s name with a small folder in front, as a folder with a picture of its own looks like a chat.
struct FolderTitle: View {
    let name: String
    init(_ name: String) { self.name = name }

    var body: some View {
        HStack(alignment:.firstTextBaseline,spacing:5) {
            Image(systemName:"folder.fill").shown().imageScale(.small).foregroundStyle(Color.secondary).accessibilityLabel("Folder")
            Text(verbatim:name)
        }
        // The line between rows starts at the folder, as it does at the name of a chat.
        .alignmentGuide(.listRowSeparatorLeading) { $0[.leading] }
    }
}
