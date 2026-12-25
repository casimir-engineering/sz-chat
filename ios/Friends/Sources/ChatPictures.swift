import ImageIO
import SwiftUI
import UIKit

/// Small pictures the library keeps: people, groups, app icons and previews of photos that aren’t here yet.
enum ChatPictures {
    private static let images = NSCache<NSString, UIImage>()
    private static let folders = ["pictures", "avatars", "thumbnails", "received"]

    /// Those of linked chats have no extension, so what the file holds decides whether it is a picture.
    static func image(_ path: String, side: Int = 320) -> UIImage? {
        guard !path.isEmpty else { return nil }
        let key = "\(side) \(path)" as NSString
        if let image = images.object(forKey:key) { return image }
        let file = URL(fileURLWithPath:path), real = file.resolvingSymlinksInPath().path
        guard folders.contains(where:{ real.hasPrefix(PrivateMedia.root.appendingPathComponent($0).resolvingSymlinksInPath().path + "/") }),
              let facts = try? file.resourceValues(forKeys:[.fileSizeKey,.isRegularFileKey,.isSymbolicLinkKey]),
              facts.isRegularFile == true, facts.isSymbolicLink != true, let size = facts.fileSize, size > 0, size <= 8 * 1024 * 1024,
              let source = CGImageSourceCreateWithURL(file as CFURL,nil),
              let small = CGImageSourceCreateThumbnailAtIndex(source,0,[kCGImageSourceCreateThumbnailFromImageAlways:true,
                  kCGImageSourceCreateThumbnailWithTransform:true,kCGImageSourceThumbnailMaxPixelSize:side] as CFDictionary) else { return nil }
        let image = UIImage(cgImage:small)
        images.setObject(image,forKey:key)
        return image
    }
}

struct Avatar: View {
    let row: JSON
    /// Inside its app’s own folder a chat doesn’t repeat which app it belongs to.
    var marked = true
    var size: CGFloat = 52

    var body: some View {
        let avatar = row.object("avatar")
        let app = row.object("app")
        let color = UInt32(avatar.text("color").dropFirst(), radix: 16) ?? 0x3498db
        if ChannelChat.isRef(row.text("conversation_id")) { ChannelIcon(size:size) }
        else { ZStack {
            Circle().fill(Color(uiColor: UIColor(rgb: color)).gradient)
            if let animal = Animals.index(avatar) { AnimalPicture(index:animal,size:size) }
            else if avatar.text("kind") == "image", let image = ChatPictures.image(avatar.text("path"),side:size > 100 ? 640 : 320) {
                Image(uiImage:image).resizable().scaledToFill().clipShape(Circle())
            } else if GroupChat.rawID(row.text("conversation_id")) != nil || row.flag("group") {
                Image(systemName:"person.3.fill").shown().font(.system(size:size * 0.42))
            } else if row.text("conversation_id") == "you" {
                Image(systemName: "bookmark").shown().font(.system(size:size * 0.42))
            } else {
                Text(verbatim:NameSigns.letters(avatar.text("initials"),of:row.text("title"))).font(.system(size:size * 0.33,weight:.semibold))
            }
        }
        .frame(width: size, height: size).foregroundStyle(.white)
        .overlay(alignment:.bottomTrailing) {
            if marked && !app.isEmpty {
                AppIcon(name:app.text("name"),size:size * 0.385,icon:app.text("icon"))
                    .padding(2).background(Color(uiColor:.systemBackground),in:Circle()).offset(x:3,y:3)
            }
        }
        .accessibilityHidden(true) }
    }
}
