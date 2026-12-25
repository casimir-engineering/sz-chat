import SwiftUI

/// A folder’s name in a list. Its picture says that it is a folder, and VoiceOver here.
struct FolderTitle: View {
    let name: String
    init(_ name: String) { self.name = name }

    var body: some View {
        Text(verbatim:name).accessibilityLabel(Text(verbatim:"Folder, " + name))
            // The line between rows starts at the name, as it does for a chat.
            .alignmentGuide(.listRowSeparatorLeading) { $0[.leading] }
    }
}
