import ImageIO
import UIKit

/// Photos for the chats of linked apps. They go out smaller, for they have a longer way than those between friends,
/// unless the person wants them as they are.
enum LinkedPhoto {
    enum Way {
        /// As small as it still looks good on a large screen.
        case smaller
        /// Untouched but for the place where it was taken.
        case original
        /// Chosen as a file: nothing about it is changed.
        case file
    }

    private static let side: CGFloat = 2560
    /// A sticker, or a photo that is small already.
    private static let little: CGFloat = 640

    /// Whether there is something to choose. Looks at the file only, so it can be asked while a page is drawn.
    static func canShrink(_ file: URL) -> Bool {
        let ext = file.pathExtension.lowercased()
        guard PrivateMedia.photos.contains(ext), ext != "gif" else { return false }
        // Most likely a screenshot, whose letters stay sharp.
        return ext != "png" || size(file) > 1_000_000
    }

    /// The copies as they are sent. Nil if one can’t be opened. Slow, so not for the main queue.
    static func made(_ files: [JSON], _ way: Way) -> [JSON]? {
        var all = [JSON]()
        for file in files {
            let old = URL(fileURLWithPath:file.text("path"))
            guard way != .file, PrivateMedia.photos.contains(old.pathExtension.lowercased()) else { all.append(file); continue }
            if way == .smaller, let bytes = smaller(old) {
                guard let made = put(bytes,for:file) else { return nil }
                all.append(made)
            } else if MediaPlace.remove(from:old) { all.append(file) }
            else {
                // Its place can’t be taken out, so the picture is written anew.
                let full = way == .original, side = full ? 12_000 : side
                guard let image = SmallPicture.photo(old,side), let made = put(SmallPicture.jpeg(image,side,quality:full ? 0.95 : 0.82),for:file) else { return nil }
                all.append(made)
            }
        }
        return all
    }

    /// Nil where it isn’t worth it, or where the picture would lose something.
    private static func smaller(_ file: URL) -> Data? {
        guard canShrink(file), let source = CGImageSourceCreateWithURL(file as CFURL,nil), let type = CGImageSourceGetType(source) as String? else { return nil }
        // One that moves. A photo of an iPhone can have more pictures in it too, of which the first is the photo.
        guard CGImageSourceGetCount(source) == 1 || ["public.heic","public.heif","public.jpeg"].contains(type) else { return nil }
        let facts = CGImageSourceCopyPropertiesAtIndex(source,0,nil) as? [CFString:Any]
        guard let width = facts?[kCGImagePropertyPixelWidth] as? CGFloat, let height = facts?[kCGImagePropertyPixelHeight] as? CGFloat,
              max(width,height) > little, facts?[kCGImagePropertyHasAlpha] as? Bool != true || !seeThrough(file),
              let image = SmallPicture.photo(file,side) else { return nil }
        let bytes = SmallPicture.jpeg(image,side,quality:0.82)
        return bytes.count * 3 <= size(file) * 2 ? bytes : nil
    }

    private static func size(_ file: URL) -> Int { (try? file.resourceValues(forKeys:[.fileSizeKey]))?.fileSize ?? 0 }

    /// Many files only say that they could be.
    private static func seeThrough(_ file: URL) -> Bool {
        guard let image = SmallPicture.photo(file,512) else { return true }
        var points = [UInt8](repeating:0,count:image.width * image.height * 4)
        let drawn = points.withUnsafeMutableBytes { room -> Bool in
            guard let page = CGContext(data:room.baseAddress,width:image.width,height:image.height,bitsPerComponent:8,bytesPerRow:image.width * 4,
                                       space:CGColorSpaceCreateDeviceRGB(),bitmapInfo:CGImageAlphaInfo.premultipliedLast.rawValue) else { return false }
            page.draw(image,in:CGRect(x:0,y:0,width:image.width,height:image.height))
            return true
        }
        return !drawn || stride(from:3,to:points.count,by:4).contains { points[$0] < 250 }
    }

    /// In a folder of its own, like every copy that is sent. The one it is made from goes.
    private static func put(_ bytes: Data, for file: JSON) -> JSON? {
        let old = URL(fileURLWithPath:file.text("path"))
        let name = (file.text("display_name").nonempty ?? old.lastPathComponent) as NSString
        let copies = PrivateMedia.root.appendingPathComponent(PrivateMedia.outgoing,isDirectory:true)
        let folder = copies.appendingPathComponent(UUID().uuidString,isDirectory:true)
        let target = folder.appendingPathComponent((name.deletingPathExtension.nonempty ?? "Photo") + ".jpg")
        guard (try? FileManager.default.createDirectory(at:folder,withIntermediateDirectories:true)) != nil,
              (try? bytes.write(to:target,options:[.atomic,.completeFileProtectionUntilFirstUserAuthentication])) != nil else {
            try? FileManager.default.removeItem(at:folder)
            return nil
        }
        let before = old.deletingLastPathComponent()
        if before.deletingLastPathComponent().lastPathComponent == PrivateMedia.outgoing { try? FileManager.default.removeItem(at:before) }
        return file.merging(["path":target.path,"display_name":target.lastPathComponent]) { _,new in new }
    }
}
