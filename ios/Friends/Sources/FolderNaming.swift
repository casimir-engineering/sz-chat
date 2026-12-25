import SwiftUI

/// Asks for the name and the picture of a new folder that something moves into.
struct NewFolderHere: View {
    /// Answers with what went wrong.
    let make: (String, ProfilePhoto?, @escaping (String?) -> Void) -> Void
    @EnvironmentObject private var core: Friends
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var photo: ProfilePhoto?
    @State private var changing = false
    @State private var saving = false
    @State private var problem: String?
    @FocusState private var writing: Bool

    private var words: String? {
        // While it is being saved, the new folder is there already, with this very name.
        if saving { return nil }
        if core.folderBook?.has(name) == true { return "You already have a folder with this name." }
        if !name.isEmpty && ChatFolder.title(name) == nil { return "Use 1–80 characters." }
        return problem
    }

    private func save() {
        guard !saving, ChatFolder.title(name) != nil, core.folderBook?.has(name) != true else { return }
        writing = false
        saving = true
        problem = nil
        make(name,photo) { error in
            saving = false
            problem = error
        }
    }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    HStack(spacing:14) {
                        if core.sharesFolders {
                            ChangeablePicture(size:64,change:{ writing = false; changing = true }) { FolderIcon(folder:nil,size:64,draft:photo) }
                        }
                        TextField("Folder name",text:$name).submitLabel(.done).focused($writing).onSubmit(save)
                    }
                } footer: { if let words { Text(verbatim:words).shown().foregroundStyle(.red) } }
            }
            .disabled(saving)
            .screen("New folder").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement:.cancellationAction) { Button(words:"Cancel") { dismiss() }.disabled(saving) }
                ToolbarItem(placement:.confirmationAction) {
                    if saving { ProgressView() } else {
                        Button(words:"Move here",action:save).disabled(ChatFolder.title(name) == nil || core.folderBook?.has(name) == true || core.editingFolders)
                    }
                }
            }
            .coveredSheet(isPresented:$changing) {
                PictureSheet(place:.folder(name),own:photo != nil,picture:{ FolderIcon(folder:nil,size:$0,draft:photo) }) { photo = $0; $1(true) }
            }
        }
        .presentationDetents([.medium,.large])
        .interactiveDismissDisabled(saving)
        .onAppear { writing = true }
    }
}
