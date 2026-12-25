import SwiftUI

/// What was asked for in the menu of a folder.
enum FolderDeed: Equatable {
    case rename(ChatFolder), picture(ChatFolder), mute(ChatFolder)
}

/// Renames or mutes a folder or changes its picture, from the list.
struct FolderActions: ViewModifier {
    @Binding var deed: FolderDeed?
    var done: () -> Void = {}
    @EnvironmentObject private var core: Friends
    @State private var renaming: ChatFolder?
    @State private var painting: ChatFolder?
    @State private var muting: ChatFolder?
    @State private var asking = false
    @State private var name = ""
    @State private var problem = ""

    private func save(_ folder: ChatFolder) {
        guard let book = core.folderBook, let now = book.folder(folder.id) else { return }
        func again(_ why: String) {
            problem = why
            DispatchQueue.main.async { renaming = folder }
        }
        guard let title = ChatFolder.title(name) else { again("Use 1–80 characters."); return }
        guard !book.has(title,own:folder.id) else { again("You already have a folder with this name."); return }
        guard title != now.name else { done(); return }
        core.updateFolders(book,actions:[["op":"rename","folder_id":folder.id,"name":title]]) { error in
            if let error { again(error) } else { done() }
        }
    }

    func body(content: Content) -> some View {
        content
            .onChange(of:deed) { _,next in
                switch next {
                case .rename(let folder): name = folder.name; problem = ""; renaming = folder
                case .picture(let folder): painting = folder
                case .mute(let folder): muting = folder; asking = true
                case nil: return
                }
                deed = nil
            }
            .alert("Rename folder",isPresented:Binding(get:{ renaming != nil },set:{ if !$0 { renaming = nil } }),presenting:renaming) { folder in
                TextField("Folder name",text:$name)
                Button("Cancel",role:.cancel) {}
                Button("Rename") { save(folder) }
            } message: { _ in if !problem.isEmpty { Text(verbatim:problem) } }
            .modifier(MuteFolderQuestion(folder:muting,asking:$asking) { core.muteFolder($0.id,true,until:$1,done:done) })
            .coveredSheet(item:$painting) { folder in
                PictureSheet(place:.folder(folder.name),own:!folder.picture.isEmpty,
                             picture:{ FolderIcon(folder:core.folderBook?.folder(folder.id) ?? folder,size:$0) }) { photo,saved in
                    core.setPicture(photo,of:["folder_id":folder.id]) { good in
                        saved(good)
                        if good { done() }
                    }
                }
            }
    }
}

/// Asks before folders go. Their chats stay, and for a moment the folders can be brought back.
struct DeleteFolders: ViewModifier {
    @Binding var folders: [ChatFolder]
    let done: (String?) -> Void
    @EnvironmentObject private var core: Friends

    private func delete(_ folders: [ChatFolder]) {
        guard let book = core.folderBook else { return }
        let gone = book.folders.filter { one in folders.contains { $0.id == one.id } }
        guard !gone.isEmpty else { return }
        core.updateFolders(book,actions:gone.map { ["op":"delete","folder_id":$0.id] }) { error in
            // An older library can't bring them back, and this one only the last eight.
            if error == nil, book.nested, gone.count <= 8 {
                ListNotes.shared.change = FolderChange(words:gone.count == 1 ? "Folder “\(gone[0].name)” deleted" : "\(gone.count) folders deleted",
                                                       back:gone.reversed().map { ["op":"restore","folder_id":$0.id] })
            }
            done(error)
        }
    }

    func body(content: Content) -> some View {
        content.alert(folders.count == 1 ? "Delete “\(folders[0].name)”?" : "Delete \(folders.count) folders?",
                      isPresented:Binding(get:{ !folders.isEmpty },set:{ if !$0 { folders = [] } }),presenting:folders.isEmpty ? nil : folders) { folders in
            Button(folders.count == 1 ? "Delete folder" : "Delete folders",role:.destructive) { delete(folders) }
            Button("Cancel",role:.cancel) {}
        } message: { Text(verbatim:note($0)) }
    }

    private func note(_ folders: [ChatFolder]) -> String {
        let filled = folders.contains { core.folderBook?.inside($0.id).isEmpty == false }
        guard folders.count == 1, let folder = folders.first else {
            return filled ? "Their chats and the folders in them stay." : "Their chats stay."
        }
        let stay = filled ? "Its chats and the folders in it stay." : "Its chats stay."
        guard let lists = core.lists(folder.ids,core.tab(of:folder)) else { return stay }
        return filled ? "\(stay) The chats show \(lists) again, unless they’re in another folder."
            : "\(stay) They show \(lists) again, unless they’re in another folder."
    }
}
