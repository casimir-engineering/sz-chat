import PhotosUI
import SwiftUI

/// A folder with the picture its owner gave it.
struct FolderIcon: View {
    let folder: ChatFolder?
    let size: CGFloat
    /// Chosen, but not saved yet.
    var draft: ProfilePhoto?
    /// In lists where chats look the same.
    var marked = false

    var body: some View {
        if let image = draft?.image ?? ChatPictures.image(folder?.picture ?? "") {
            let picture = Image(uiImage:image).resizable().scaledToFill().frame(width:size,height:size)
            Group { if marked { picture.modifier(FolderMark(size:size)) } else { picture.clipShape(Circle()) } }.accessibilityHidden(true)
        } else {
            Image(systemName:"folder.fill").shown().font(.system(size:size * 0.42)).foregroundStyle(.tint)
                .frame(width:size,height:size).background(Color.accentColor.opacity(0.14),in:Circle()).accessibilityHidden(true)
        }
    }
}

extension Friends {
    /// Folders are the same on all of the person's devices, with pictures. Older libraries know neither.
    var sharesFolders: Bool { list["folders_revision"] is Int }

    static func choice(_ photo: ProfilePhoto?) -> JSON {
        photo.map { ["kind":"image","data_base64":$0.jpeg.base64EncodedString()] } ?? ["kind":"none"]
    }

    /// For a folder or a linked app. Without a photo the picture goes.
    func setPicture(_ photo: ProfilePhoto?, of target: JSON, done: @escaping (Bool) -> Void) {
        guard ready, sharesFolders else { done(false); return }
        var fields = target
        fields["picture"] = Self.choice(photo)
        call("set_folder_picture",fields,showResultMessage:false,failure:{ _ in done(false) }) { _ in
            if target["app_id"] != nil { self.refreshApps(now:true) } else { self.refreshFolders() }
            done(true)
        }
    }
}

extension PhotosPickerItem {
    /// Cut to a square and small, as pictures of people are.
    @MainActor func portrait() async -> ProfilePhoto? {
        guard let data = try? await loadTransferable(type:Data.self) else { return nil }
        return await Task.detached(priority:.userInitiated) { ProfilePhoto.prepare(data) }.value
    }
}
