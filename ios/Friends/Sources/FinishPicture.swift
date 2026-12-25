import CoreGraphics
import Foundation

/// A picture as single points, each 0xAARRGGBB.
struct Pixels: Sendable {
    let width: Int, height: Int
    var points: [UInt32]

    init(width: Int, height: Int, points: [UInt32]) { self.width = width; self.height = height; self.points = points }

    /// `side`: squeezed into a square of this many points.
    init?(_ image: CGImage, side: Int? = nil) {
        width = side ?? image.width
        height = side ?? image.height
        var bytes = [UInt8](repeating:0,count:width * height * 4)
        let (w,h) = (width,height)
        let drawn = bytes.withUnsafeMutableBytes { place -> Bool in
            guard let context = CGContext(data:place.baseAddress,width:w,height:h,bitsPerComponent:8,bytesPerRow:w * 4,space:CGColorSpace(name:CGColorSpace.sRGB)!,
                                          bitmapInfo:CGImageAlphaInfo.premultipliedLast.rawValue) else { return false }
            context.interpolationQuality = .high
            context.draw(image,in:CGRect(x:0,y:0,width:w,height:h))
            return true
        }
        guard drawn else { return nil }
        points = (0..<w * h).map { at in
            let alpha = UInt32(bytes[at * 4 + 3])
            func part(_ n: Int) -> UInt32 { alpha == 0 ? 0 : min(255,(UInt32(bytes[at * 4 + n]) * 255 + alpha / 2) / alpha) }
            return alpha << 24 | part(0) << 16 | part(1) << 8 | part(2)
        }
    }

    var image: CGImage? {
        var bytes = [UInt8](repeating:0,count:points.count * 4)
        for at in points.indices {
            let point = points[at], alpha = point >> 24
            for (n,shift) in [UInt32(16),8,0].enumerated() { bytes[at * 4 + n] = UInt8(((point >> shift & 255) * alpha + 127) / 255) }
            bytes[at * 4 + 3] = UInt8(alpha)
        }
        let (w,h) = (width,height)
        return bytes.withUnsafeMutableBytes { place in
            CGContext(data:place.baseAddress,width:w,height:h,bitsPerComponent:8,bytesPerRow:w * 4,space:CGColorSpace(name:CGColorSpace.sRGB)!,
                      bitmapInfo:CGImageAlphaInfo.premultipliedLast.rawValue)?.makeImage()
        }
    }

    /// One colour all over, such as the small picture of a white logo on white.
    static func empty(_ image: CGImage) -> Bool {
        guard let points = Pixels(image,side:64)?.points else { return true }
        return [UInt32(24),16,8,0].allSatisfy { shift in
            let parts = points.map { $0 >> shift & 255 }
            return (parts.max() ?? 0) - (parts.min() ?? 0) < 12
        }
    }
}

enum PictureColor {
    static let white: UInt32 = 0xFFFFFFFF, night: UInt32 = 0xFF26313C

    /// How far apart two colours are, 0 to 255.
    static func apart(_ a: UInt32, _ b: UInt32) -> Int {
        func part(_ shift: UInt32) -> Int { abs(Int(a >> shift & 255) - Int(b >> shift & 255)) }
        return max(part(16),part(8),part(0))
    }
    static func luminance(_ color: UInt32) -> Double {
        func part(_ shift: UInt32) -> Double {
            let value = Double(color >> shift & 255) / 255
            return value <= 0.04045 ? value / 12.92 : pow((value + 0.055) / 1.055,2.4)
        }
        return 0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
    }
    static func contrast(_ a: UInt32, _ b: UInt32) -> Double {
        let x = luminance(a), y = luminance(b)
        return (max(x,y) + 0.05) / (min(x,y) + 0.05)
    }
    static func average(_ colors: [UInt32]) -> UInt32? {
        guard !colors.isEmpty else { return nil }
        func part(_ shift: UInt32) -> UInt32 { UInt32(colors.reduce(0) { $0 + Int($1 >> shift & 255) } / colors.count) << shift }
        return 0xFF000000 | part(16) | part(8) | part(0)
    }
}

/// Makes a round picture of the one subject in a picture, done here and exactly.
enum FinishPicture {
    private static let side = 512
    private struct Box: Equatable {
        var left: Int, top: Int, right: Int, bottom: Int
        var width: Int { right - left }
        var height: Int { bottom - top }
    }

    /// `subject`: where it is, as parts of width and height. Cropped to it, and where the background is plain, on the colour `ground`
    /// (nil: the colour it has). A plain `symbol` in one colour is drawn like the app’s own icons, in white.
    static func finish(_ image: CGImage, subject: CGRect, ground: UInt32?, symbol: Bool) -> CGImage? {
        guard let all = Pixels(image) else { return nil }
        let width = all.width, height = all.height, points = all.points
        func clamp(_ value: Double, _ low: Int, _ high: Int) -> Int { min(max(Int(value),low),high) }
        var box = Box(left:clamp(subject.minX * Double(width),0,width - 1),top:clamp(subject.minY * Double(height),0,height - 1),
                      right:clamp((subject.maxX * Double(width)).rounded(),1,width),bottom:clamp((subject.maxY * Double(height)).rounded(),1,height))
        if box.width < max(1,width / 10) || box.height < max(1,height / 10) { box = Box(left:0,top:0,right:width,bottom:height) }

        let clear = points.reduce(0) { $0 + ($1 >> 24 < 128 ? 1 : 0) } > points.count / 50
        let plain = clear ? nil : edge(points,width,height,part:ground != nil || symbol ? 0.5 : 0.9)
        if !clear && plain == nil { return photo(image,box) }

        // How much of each point belongs to the subject.
        let cover = plain.map { outside(points,width,height,ground:$0,holes:symbol) } ?? points.map { Float($0 >> 24) / 255 }
        func empty(_ x: Int, _ y: Int) -> Bool { cover[y * width + x] < 0.1 }
        // The box of a model is only about right. It grows until it cuts nothing, and then shrinks to what is there.
        func column(_ x: Int) -> Bool { (box.top..<box.bottom).allSatisfy { empty(x,$0) } }
        func row(_ y: Int) -> Bool { (box.left..<box.right).allSatisfy { empty($0,y) } }
        var before: Box
        repeat {
            before = box
            while box.left > 0, !column(box.left) { box.left -= 1 }
            while box.right < width, !column(box.right - 1) { box.right += 1 }
            while box.top > 0, !row(box.top) { box.top -= 1 }
            while box.bottom < height, !row(box.bottom - 1) { box.bottom += 1 }
        } while before != box
        while box.width > 1, column(box.left) { box.left += 1 }
        while box.width > 1, column(box.right - 1) { box.right -= 1 }
        while box.height > 1, row(box.top) { box.top += 1 }
        while box.height > 1, row(box.bottom - 1) { box.bottom -= 1 }
        if box.width < 8 && box.height < 8 { return photo(image,Box(left:0,top:0,right:width,bottom:height)) }

        let midX = Double(box.left + box.right) / 2, midY = Double(box.top + box.bottom) / 2
        var strong = [UInt32](), reach = 0.0
        for y in box.top..<box.bottom {
            for x in box.left..<box.right where !empty(x,y) {
                reach = max(reach,hypot(Double(x) + 0.5 - midX,Double(y) + 0.5 - midY))
                if cover[y * width + x] > 0.95 { strong.append(points[y * width + x]) }
            }
        }
        let middle = PictureColor.average(strong)
        let one = middle.map { middle in Double(strong.reduce(0) { $0 + (PictureColor.apart($1,middle) < 30 ? 1 : 0) }) > Double(strong.count) * 0.92 } ?? false
        let white = symbol && one && (ground.map { PictureColor.contrast($0,PictureColor.white) > 2.5 } ?? true)
        var under = ground ?? plain ?? (middle.map { PictureColor.contrast($0,PictureColor.white) < 1.6 } == true ? PictureColor.night : PictureColor.white)
        if white && ground == nil { under = PictureColor.night }
        if !white, one, let middle, PictureColor.contrast(under,middle) < 1.6 {
            under = PictureColor.contrast(middle,PictureColor.white) > PictureColor.contrast(middle,PictureColor.night) ? PictureColor.white : PictureColor.night
        }

        var cut = Pixels(width:box.width,height:box.height,points:[UInt32](repeating:0,count:box.width * box.height))
        for y in 0..<box.height {
            for x in 0..<box.width {
                let at = (y + box.top) * width + x + box.left, part = cover[at], alpha = UInt32((part * 255).rounded())
                if alpha == 0 { continue }
                var color = points[at] & 0xFFFFFF
                if white { color = 0xFFFFFF } else if let plain, part <= 0.99 {
                    // Takes the old background out of the soft edge.
                    func pure(_ shift: UInt32) -> UInt32 {
                        let value = (Float(points[at] >> shift & 255) - (1 - part) * Float(plain >> shift & 255)) / part
                        return UInt32(min(max(value.rounded(),0),255)) << shift
                    }
                    color = pure(16) | pure(8) | pure(0)
                }
                cut.points[y * box.width + x] = color | alpha << 24
            }
        }
        // A symbol as large as the app's own icons, what is round itself fills the circle, anything else is as large as the circle allows.
        let short = Double(min(box.width,box.height)), long = Double(max(box.width,box.height))
        let round = short > 0.94 * long && (0..<72).allSatisfy { step in
            let turn = Double(step) * .pi / 36
            return !empty(Int(midX + 0.46 * short * cos(turn)),Int(midY + 0.46 * short * sin(turn)))
        }
        let full = Double(side), scale = white ? full * 0.55 / long : round ? full / (short * 0.97) : full / (2 * reach * 1.14)
        guard let drawing = cut.image, let context = canvas() else { return nil }
        context.setFillColor(red:CGFloat(under >> 16 & 255) / 255,green:CGFloat(under >> 8 & 255) / 255,blue:CGFloat(under & 255) / 255,alpha:1)
        context.fill(CGRect(x:0,y:0,width:side,height:side))
        let wide = Double(box.width) * scale, high = Double(box.height) * scale
        context.draw(drawing,in:CGRect(x:(full - wide) / 2,y:(full - high) / 2,width:wide,height:high))
        return context.makeImage()
    }

    private static func canvas() -> CGContext? {
        let context = CGContext(data:nil,width:side,height:side,bitsPerComponent:8,bytesPerRow:0,space:CGColorSpace(name:CGColorSpace.sRGB)!,
                                bitmapInfo:CGImageAlphaInfo.noneSkipLast.rawValue)
        context?.interpolationQuality = .high
        return context
    }

    /// A picture that fills its frame: a square around the subject, with a little room.
    private static func photo(_ image: CGImage, _ box: Box) -> CGImage? {
        let most = min(image.width,image.height), size = min(max(Int((Double(max(box.width,box.height)) * 1.2).rounded()),1),most)
        let left = min(max((box.left + box.right - size) / 2,0),image.width - size), top = min(max((box.top + box.bottom - size) / 2,0),image.height - size)
        guard let square = image.cropping(to:CGRect(x:left,y:top,width:size,height:size)), let context = canvas() else { return nil }
        context.draw(square,in:CGRect(x:0,y:0,width:side,height:side))
        return context.makeImage()
    }

    /// The colour of the background, if at least the `part` of the edge has the same. The subject may touch the edge.
    private static func edge(_ points: [UInt32], _ width: Int, _ height: Int, part: Double) -> UInt32? {
        var edge = [UInt32]()
        for x in 0..<width { edge.append(points[x]); edge.append(points[(height - 1) * width + x]) }
        for y in 0..<height { edge.append(points[y * width]); edge.append(points[y * width + width - 1]) }
        func middle(_ shift: UInt32) -> UInt32 { edge.map { $0 >> shift & 255 }.sorted()[edge.count / 2] << shift }
        let color = 0xFF000000 | middle(16) | middle(8) | middle(0)
        return Double(edge.reduce(0) { $0 + (PictureColor.apart($1,color) < 20 ? 1 : 0) }) > Double(edge.count) * part ? color : nil
    }

    /// 0 for the background that reaches the edge, 1 for the subject, and in between where they meet.
    private static func outside(_ points: [UInt32], _ width: Int, _ height: Int, ground: UInt32, holes: Bool) -> [Float] {
        var cover = [Float](repeating:1,count:points.count)
        let far = points.map { PictureColor.apart($0,ground) }
        var queue = [Int]()
        func visit(_ at: Int) { if cover[at] == 1 && far[at] < 24 { cover[at] = 0; queue.append(at) } }
        for x in 0..<width { visit(x); visit((height - 1) * width + x) }
        for y in 0..<height { visit(y * width); visit(y * width + width - 1) }
        var next = 0
        while next < queue.count {
            let at = queue[next], x = at % width
            next += 1
            if x > 0 { visit(at - 1) }
            if x < width - 1 { visit(at + 1) }
            if at >= width { visit(at - width) }
            if at < points.count - width { visit(at + width) }
        }
        // In a symbol, the inside of a ring is background too.
        if holes { for at in points.indices where far[at] < 24 { cover[at] = 0 } }
        // The soft edge is one or two points wide.
        var soft = cover
        for y in 0..<height {
            for x in 0..<width {
                let at = y * width + x
                if cover[at] == 0 || far[at] >= 200 { continue }
                var beside = false, most = far[at]
                for ny in max(0,y - 2)...min(height - 1,y + 2) {
                    for nx in max(0,x - 2)...min(width - 1,x + 2) {
                        let near = ny * width + nx
                        if cover[near] == 0 && abs(nx - x) < 2 && abs(ny - y) < 2 { beside = true }
                        most = max(most,far[near])
                    }
                }
                if beside && most > 0 { soft[at] = min(max(Float(far[at]) / Float(most),0.02),1) }
            }
        }
        return soft
    }
}
