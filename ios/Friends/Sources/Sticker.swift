import ImageIO
import SwiftUI
import UniformTypeIdentifiers

/// The pictures of a sticker, read one after another. A hostile file can only cost a small one at a time.
final class StickerFilm: @unchecked Sendable {
    private let source: CGImageSource
    let count: Int

    init?(_ path: String) {
        guard PrivateMedia.directory(of:path) != nil else { return nil }
        let file = URL(fileURLWithPath:path)
        guard let facts = try? file.resourceValues(forKeys:[.isRegularFileKey,.isSymbolicLinkKey,.fileSizeKey]),
              facts.isRegularFile == true, facts.isSymbolicLink != true, let bytes = facts.fileSize, bytes > 0, bytes <= 32 * 1024 * 1024,
              let source = CGImageSourceCreateWithURL(file as CFURL,[kCGImageSourceShouldCache:false] as CFDictionary),
              let info = CGImageSourceCopyPropertiesAtIndex(source,0,nil) as? [CFString:Any],
              let width = info[kCGImagePropertyPixelWidth] as? Int, let height = info[kCGImagePropertyPixelHeight] as? Int,
              width > 0, height > 0, width <= 8192, height <= 8192 else { return nil }
        self.source = source
        count = width * height <= 1500 * 1500 && bytes <= 8 * 1024 * 1024 ? max(1,CGImageSourceGetCount(source)) : 1
    }

    func picture(_ index: Int, side: Int = 480) -> UIImage? {
        CGImageSourceCreateThumbnailAtIndex(source,index,[kCGImageSourceCreateThumbnailFromImageAlways:true,
            kCGImageSourceCreateThumbnailWithTransform:true,kCGImageSourceThumbnailMaxPixelSize:side] as CFDictionary).map { UIImage(cgImage:$0) }
    }

    func pause(_ index: Int) -> Double { Self.pause(source,index) }

    static func pause(_ source: CGImageSource, _ index: Int) -> Double {
        let info = CGImageSourceCopyPropertiesAtIndex(source,index,nil) as? [CFString:Any] ?? [:]
        let kinds: [(CFString,CFString)] = [(kCGImagePropertyGIFDictionary,kCGImagePropertyGIFUnclampedDelayTime),
                                            (kCGImagePropertyWebPDictionary,kCGImagePropertyWebPUnclampedDelayTime),
                                            (kCGImagePropertyPNGDictionary,kCGImagePropertyAPNGUnclampedDelayTime)]
        let time = kinds.lazy.compactMap { (info[$0.0] as? [CFString:Any])?[$0.1] as? Double }.first ?? 0
        // Many files leave the time out or ask for none, and everyone shows those ten times a second.
        return time < 0.011 ? 0.1 : min(time,10)
    }
}

/// A sticker as it was sent, moving if it does. It opens nothing.
struct Sticker: View {
    let path: String?
    let thumbnail: JSON
    var side: CGFloat = 160
    @Environment(\.accessibilityPlayAnimatedImages) private var plays
    @State private var image: UIImage?

    private static let first = NSCache<NSString,UIImage>()

    private var still: UIImage? {
        image ?? path.flatMap { Self.first.object(forKey:$0 as NSString) } ?? ChatPictures.image(thumbnail.text("path"))
    }

    /// The place a sticker of these sides takes in a chat.
    static func size(_ sides: JSON, side: CGFloat = 160) -> CGSize? {
        guard let width = sides["width"] as? Int, let height = sides["height"] as? Int, width > 0, height > 0 else { return nil }
        let scale = side / CGFloat(max(width,height))
        return CGSize(width:max(44,CGFloat(width) * scale),height:max(44,CGFloat(height) * scale))
    }

    private var size: CGSize {
        var size = CGSize(width:thumbnail["width"] as? Int ?? 0,height:thumbnail["height"] as? Int ?? 0)
        if size.width <= 0 || size.height <= 0 { size = still?.size ?? CGSize(width:1,height:1) }
        let scale = side / max(size.width,size.height)
        return CGSize(width:max(44,size.width * scale),height:max(44,size.height * scale))
    }

    var body: some View {
        ZStack {
            if let still { Image(uiImage:still).resizable().scaledToFit() }
            else { RoundedRectangle(cornerRadius:11).fill(Color.secondary.opacity(0.14)) }
        }
        .frame(width:size.width,height:size.height)
        .accessibilityElement().accessibilityLabel("Sticker").accessibilityAddTraits(.isImage)
        .task(id:(path ?? "") + (plays ? "" : " still")) { await play() }
    }

    private func play() async {
        guard let path else { return }
        let opened = await Task.detached(priority:.userInitiated) { () -> (StickerFilm,UIImage)? in
            guard let film = StickerFilm(path), let picture = film.picture(0) else { return nil }
            return (film,picture)
        }.value
        guard !Task.isCancelled, let (film,picture) = opened else { return }
        Self.first.setObject(picture,forKey:path as NSString)
        image = picture
        guard plays, film.count > 1 else { return }
        var index = 0
        while !Task.isCancelled {
            let shown = ContinuousClock.now, now = index, next = (index + 1) % film.count
            let coming = await Task.detached(priority:.utility) { (film.pause(now),film.picture(next)) }.value
            try? await Task.sleep(until:shown + .seconds(coming.0),clock:.continuous)
            guard !Task.isCancelled else { return }
            if let picture = coming.1 { image = picture }
            index = next
        }
    }
}
