import AVFoundation
import ImageIO
import UIKit
import UniformTypeIdentifiers

/// The picture the other person sees until a photo or video itself has arrived.
enum SmallPicture {
    static let side: CGFloat = 512
    static var folder: URL { PrivateMedia.root.appendingPathComponent("Previews",isDirectory:true) }

    /// The file as it is sent, with its small picture where one can be made. Slow, so not for the main queue.
    static func added(_ file: JSON) -> JSON {
        guard let picture = make(URL(fileURLWithPath:file.text("path"))) else { return file }
        return file.merging(["preview":picture.path]) { _,new in new }
    }

    static func remove(_ path: String) {
        guard !path.isEmpty else { return }
        try? FileManager.default.removeItem(atPath:path)
    }

    private static func make(_ file: URL) -> URL? {
        let ext = file.pathExtension.lowercased()
        guard let image = PrivateMedia.photos.contains(ext) ? photo(file,side) : PrivateMedia.videos.contains(ext) ? frame(file) : nil else { return nil }
        let bytes = jpeg(image,side)
        let target = folder.appendingPathComponent(UUID().uuidString + ".jpg")
        guard bytes.count <= 512 * 1024,
              (try? FileManager.default.createDirectory(at:folder,withIntermediateDirectories:true)) != nil,
              (try? bytes.write(to:target,options:[.atomic,.completeFileProtectionUntilFirstUserAuthentication])) != nil else { return nil }
        return target
    }

    /// A photo as large as fits in `limit` bytes, without its place and camera details. Slow, so not for the main queue.
    static func fitting(_ file: URL, limit: Int) -> Data? {
        guard let image = photo(file,2400) else { return nil }
        for side: CGFloat in [2400,1600,1000] {
            let bytes = jpeg(image,side)
            if bytes.count <= limit { return bytes }
        }
        return nil
    }

    /// The same for a model that looks at it, large enough to read a screenshot.
    static func readable(_ file: URL) -> Data? { photo(file,2048).map { jpeg($0,2048) } }

    /// Large enough to read what is in it. Slow, so not for the main queue.
    static func whole(_ file: URL) -> UIImage? { photo(file,2400).map { UIImage(cgImage:$0) } }

    /// A photo, or the first picture of a video, at most `side` wide and high.
    static func still(_ file: URL, _ side: CGFloat) async -> UIImage? {
        await Task.detached(priority:.userInitiated) {
            (PrivateMedia.videos.contains(file.pathExtension.lowercased()) ? frame(file,side) : photo(file,side)).map { UIImage(cgImage:$0) }
        }.value
    }

    static func jpeg(_ image: CGImage, _ side: CGFloat, quality: CGFloat = 0.7) -> Data {
        let scale = min(1,side / CGFloat(max(image.width,image.height,1)))
        let size = CGSize(width:max(1,floor(CGFloat(image.width) * scale)),height:max(1,floor(CGFloat(image.height) * scale)))
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        format.opaque = true
        format.preferredRange = .standard
        // White, as in the chat, where the picture is see-through.
        return UIGraphicsImageRenderer(size:size,format:format).jpegData(withCompressionQuality:quality) { context in
            UIColor.white.setFill()
            context.fill(CGRect(origin:.zero,size:size))
            UIImage(cgImage:image).draw(in:CGRect(origin:.zero,size:size))
        }
    }

    static func photo(_ file: URL, _ side: CGFloat) -> CGImage? {
        guard let source = CGImageSourceCreateWithURL(file as CFURL,nil) else { return nil }
        return CGImageSourceCreateThumbnailAtIndex(source,0,[kCGImageSourceCreateThumbnailFromImageAlways:true,
            kCGImageSourceCreateThumbnailWithTransform:true,kCGImageSourceThumbnailMaxPixelSize:side] as CFDictionary)
    }

    static func frame(_ file: URL, _ side: CGFloat = side) -> CGImage? {
        let frames = AVAssetImageGenerator(asset:AVURLAsset(url:file))
        frames.appliesPreferredTrackTransform = true
        frames.maximumSize = CGSize(width:side,height:side)
        return try? frames.copyCGImage(at:.zero,actualTime:nil)
    }
}
