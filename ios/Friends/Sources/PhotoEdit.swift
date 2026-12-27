import SwiftUI
import UIKit

enum PhotoBrush: CaseIterable { case pen, marker, blur }

/// Points and `width` are parts of the photo as it was taken, so a line stays where it is when the photo is cut or turned.
struct PhotoLine: Equatable {
    let brush: PhotoBrush
    let color: UIColor
    let width: CGFloat
    var points: [CGPoint]

    func path(in size: CGSize) -> Path {
        Path { path in
            for (index, point) in points.enumerated() {
                let at = CGPoint(x:point.x * size.width,y:point.y * size.height)
                guard index > 0 else { path.move(to:at); path.addLine(to:CGPoint(x:at.x + 0.01,y:at.y)); continue }
                let before = CGPoint(x:points[index - 1].x * size.width,y:points[index - 1].y * size.height)
                path.addQuadCurve(to:CGPoint(x:(at.x + before.x) / 2,y:(at.y + before.y) / 2),control:before)
                if index == points.count - 1 { path.addLine(to:at) }
            }
        }
    }

    func style(in size: CGSize) -> StrokeStyle { StrokeStyle(lineWidth:width * max(size.width,size.height),lineCap:.round,lineJoin:.round) }
}

/// What is done to a photo: `turns` by 90° to the right, then `mirrored` left to right, then cut to `crop`, in parts of the turned photo.
struct PhotoEdit: Equatable {
    static let all = CGRect(x:0,y:0,width:1,height:1)
    var turns = 0
    var mirrored = false
    var crop = all
    var lines = [PhotoLine]()

    var placed: Bool { turns == 0 && !mirrored && crop == Self.all }
    var none: Bool { placed && lines.isEmpty }

    mutating func turnLeft() {
        turns = (turns + (mirrored ? 1 : 3)) % 4
        crop = CGRect(x:crop.minY,y:1 - crop.maxX,width:crop.height,height:crop.width)
    }

    mutating func mirror() {
        mirrored.toggle()
        crop.origin.x = 1 - crop.maxX
    }

    /// The largest square in the middle of what is left of the photo.
    mutating func makeSquare(_ photo: CGSize) {
        let all = size(photo)
        let side = min(all.width * crop.width,all.height * crop.height)
        crop = CGRect(x:crop.midX - side / all.width / 2,y:crop.midY - side / all.height / 2,width:side / all.width,height:side / all.height)
    }

    func size(_ photo: CGSize) -> CGSize { turns % 2 == 0 ? photo : CGSize(width:photo.height,height:photo.width) }

    /// From the photo as it was taken to the turned one.
    func turned(_ photo: CGSize) -> CGAffineTransform {
        let to = size(photo)
        return CGAffineTransform(translationX:-photo.width / 2,y:-photo.height / 2)
            .concatenating(CGAffineTransform(rotationAngle:CGFloat(turns) * .pi / 2))
            .concatenating(CGAffineTransform(scaleX:mirrored ? -1 : 1,y:1))
            .concatenating(CGAffineTransform(translationX:to.width / 2,y:to.height / 2))
    }
}

/// A photo to be changed, in memory only while that is done.
final class EditedPhoto {
    let image: CGImage
    /// The photo in blocks too large to read anything in.
    let blocks: CGImage
    var size: CGSize { CGSize(width:image.width,height:image.height) }
    /// It can be clear in places.
    var clear: Bool { ![.none,.noneSkipFirst,.noneSkipLast].contains(image.alphaInfo) }

    init?(_ file: URL, side: CGFloat) {
        guard let image = SmallPicture.photo(file,side), let blocks = SmallPicture.photo(file,28) else { return nil }
        self.image = image
        self.blocks = blocks
    }

    /// Slow, so not for the main queue. It holds nothing else of the photo, neither what was cut off nor where it was taken.
    func jpeg(_ edit: PhotoEdit) -> Data {
        let turned = edit.size(size)
        let area = CGRect(x:edit.crop.minX * turned.width,y:edit.crop.minY * turned.height,
                          width:edit.crop.width * turned.width,height:edit.crop.height * turned.height)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        format.opaque = true
        format.preferredRange = .standard
        let out = CGSize(width:max(1,area.width.rounded(.down)),height:max(1,area.height.rounded(.down)))
        return UIGraphicsImageRenderer(size:out,format:format).jpegData(withCompressionQuality:0.9) { made in
            let context = made.cgContext
            UIColor.white.setFill()
            made.fill(CGRect(origin:.zero,size:out))
            context.concatenate(edit.turned(size).concatenating(CGAffineTransform(translationX:-area.minX,y:-area.minY)))
            let whole = CGRect(origin:.zero,size:size)
            UIImage(cgImage:image).draw(in:whole)
            for line in edit.lines {
                let path = line.path(in:size).strokedPath(line.style(in:size)).cgPath
                context.saveGState()
                context.addPath(path)
                switch line.brush {
                case .pen: context.setFillColor(line.color.cgColor); context.fillPath()
                case .marker: context.setFillColor(line.color.withAlphaComponent(0.45).cgColor); context.fillPath()
                case .blur:
                    context.clip()
                    context.interpolationQuality = .none
                    UIImage(cgImage:blocks).draw(in:whole)
                }
                context.restoreGState()
            }
        }
    }

    /// At most `side` wide and high, and without anything else of the photo: PNG where it is clear in places, else JPEG.
    /// Slow, so not for the main queue.
    func sticker(_ edit: PhotoEdit, side: CGFloat) -> (bytes: Data, clear: Bool) {
        let turned = edit.size(size)
        let area = CGRect(x:edit.crop.minX * turned.width,y:edit.crop.minY * turned.height,
                          width:edit.crop.width * turned.width,height:edit.crop.height * turned.height)
        let scale = min(1,side / max(area.width,area.height,1))
        let out = CGSize(width:max(1,(area.width * scale).rounded(.down)),height:max(1,(area.height * scale).rounded(.down)))
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        format.opaque = !clear
        format.preferredRange = .standard
        let made = UIGraphicsImageRenderer(size:out,format:format).image { made in
            let context = made.cgContext
            context.interpolationQuality = .high
            context.concatenate(edit.turned(size).concatenating(CGAffineTransform(translationX:-area.minX,y:-area.minY))
                .concatenating(CGAffineTransform(scaleX:out.width / area.width,y:out.height / area.height)))
            UIImage(cgImage:image).draw(in:CGRect(origin:.zero,size:size))
        }
        if clear, made.seesThrough, let bytes = made.pngData() { return (bytes,true) }
        return (made.jpegData(compressionQuality:0.9) ?? Data(),false)
    }

    func draw(_ context: GraphicsContext, _ edit: PhotoEdit, _ place: CGAffineTransform, _ lines: [PhotoLine]) {
        var context = context
        context.concatenate(edit.turned(size).concatenating(place))
        let whole = CGRect(origin:.zero,size:size)
        context.draw(Image(decorative:image,scale:1),in:whole)
        for line in lines {
            let path = line.path(in:size)
            let style = line.style(in:size)
            switch line.brush {
            case .pen: context.stroke(path,with:.color(Color(uiColor:line.color)),style:style)
            case .marker: context.stroke(path,with:.color(Color(uiColor:line.color).opacity(0.45)),style:style)
            case .blur:
                var part = context
                part.clip(to:path.strokedPath(style))
                part.draw(Image(decorative:blocks,scale:1).interpolation(.none),in:whole)
            }
        }
    }
}

/// Where `part` of the turned photo lies when it is shown as large as `room` allows, moved by `pan` and enlarged by `zoom`.
struct PhotoSpot {
    let area: CGRect
    let scale: CGFloat
    let transform: CGAffineTransform

    init(_ from: CGSize, _ part: CGRect, in room: CGRect, zoom: CGFloat = 1, pan: CGSize = .zero) {
        let wide = max(1,from.width * part.width)
        let high = max(1,from.height * part.height)
        scale = min(room.width / wide,room.height / high) * zoom
        area = CGRect(x:room.midX - wide * scale / 2 + pan.width,y:room.midY - high * scale / 2 + pan.height,width:wide * scale,height:high * scale)
        transform = CGAffineTransform(translationX:-part.minX * from.width,y:-part.minY * from.height)
            .concatenating(CGAffineTransform(scaleX:scale,y:scale))
            .concatenating(CGAffineTransform(translationX:area.minX,y:area.minY))
    }
}

private extension UIImage {
    /// Whether any spot is clear, also only a little.
    var seesThrough: Bool {
        guard let picture = cgImage else { return false }
        var solid = [UInt8](repeating:0,count:picture.width * picture.height)
        let drawn = solid.withUnsafeMutableBytes { bytes -> Bool in
            guard let context = CGContext(data:bytes.baseAddress,width:picture.width,height:picture.height,bitsPerComponent:8,bytesPerRow:picture.width,
                                          space:CGColorSpaceCreateDeviceGray(),bitmapInfo:CGImageAlphaInfo.alphaOnly.rawValue) else { return false }
            context.draw(picture,in:CGRect(x:0,y:0,width:picture.width,height:picture.height))
            return true
        }
        return !drawn || solid.contains { $0 < 250 }
    }
}
