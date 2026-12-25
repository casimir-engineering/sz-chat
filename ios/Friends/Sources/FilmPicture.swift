import AVFoundation
import SwiftUI

/// A video that is here: its first picture with a play sign, in the place its preview had.
struct FilmPicture: View {
    let path: String
    let icon: String
    let seconds: Double
    @State private var picture: UIImage?

    /// The place of a video, nil for a file without a picture in it. Read once, so that nothing moves in the chat later.
    @MainActor static func place(_ path: String) -> CGSize? {
        if let known = places[path] { return known }
        guard PrivateMedia.directory(of:path) != nil, FileManager.default.fileExists(atPath:path) else { return nil }
        let track = asset(path).tracks(withMediaType:.video).first
        let turned = track.map { CGRect(origin:.zero,size:$0.naturalSize).applying($0.preferredTransform).size }
        let place = turned.flatMap { size -> CGSize? in
            guard abs(size.width) > 0, abs(size.height) > 0 else { return nil }
            return BubblePictures.fitted(CGSize(width:abs(size.width),height:abs(size.height)),enlarge:true)
        }
        places[path] = .some(place)
        return place
    }

    var body: some View {
        PicturePlace(picture:picture ?? Self.pictures.object(forKey:path as NSString),icon:icon,size:Self.place(path) ?? CGSize(width:220,height:220),
                     sign:.play,note:seconds > 0 ? voiceTime(seconds) : "")
            .task(id:path) { picture = await Self.load(path) }
    }

    @MainActor private static var places: [String:CGSize?] = [:]
    private static let pictures = NSCache<NSString, UIImage>()

    /// Only what is in the file itself, nothing it may point to.
    private static func asset(_ path: String) -> AVURLAsset {
        AVURLAsset(url:URL(fileURLWithPath:path),options:[AVURLAssetReferenceRestrictionsKey:AVAssetReferenceRestrictions.forbidAll.rawValue])
    }

    private static func load(_ path: String) async -> UIImage? {
        if let image = pictures.object(forKey:path as NSString) { return image }
        let frames = AVAssetImageGenerator(asset:asset(path))
        frames.appliesPreferredTrackTransform = true
        frames.maximumSize = CGSize(width:900,height:900)
        guard let image = (try? await frames.image(at:.zero).image).map({ UIImage(cgImage:$0) }) else { return nil }
        pictures.setObject(image,forKey:path as NSString)
        return image
    }
}
