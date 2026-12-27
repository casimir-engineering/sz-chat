import Foundation
import ImageIO

/// Makes a moving picture small enough for a sticker, as a GIF: the system can’t write a moving WebP.
/// Its own sides first, then its sides, its pictures a second and how exact they are, together.
struct SmallerMovie {
    enum Failure: Error { case unfit }

    /// `least`: how long each picture is seen at least, in seconds. `near`: how far a color may be off before that spot is drawn again.
    private struct Step {
        let side: Int, least: Double, near: Int
        func weight(_ longest: Int, _ usual: Double) -> Double {
            let side = Double(min(side,longest))
            return side * side / max(least,usual) / (1 + Double(near) / 16)
        }
    }
    private static let steps = [Step(side:512,least:0.03,near:4),Step(side:512,least:0.05,near:8),Step(side:448,least:0.05,near:10),
        Step(side:400,least:0.06,near:12),Step(side:352,least:0.06,near:14),Step(side:320,least:0.08,near:16),Step(side:272,least:0.1,near:16),
        Step(side:224,least:0.1,near:18),Step(side:176,least:0.12,near:20),Step(side:144,least:0.16,near:20)]

    let source: CGImageSource
    let width: Int
    let height: Int

    /// Slow, so not for the main queue. One that is very long ends earlier.
    func gif(most: Int) throws -> Data {
        let pauses = try (0..<min(5000,CGImageSourceGetCount(source))).map { index in
            try Task.checkCancellation()
            return StickerFilm.pause(source,index)
        }
        let length = pauses.reduce(0,+), usual = length / Double(max(1,pauses.count))
        let longest = max(width,height)
        var at = 0
        while true {
            let step = Self.steps[at], last = at == Self.steps.count - 1
            guard let first = picture(0,step.side) else { throw Failure.unfit }
            let made = GIFWriter(width:first.width,height:first.height,near:step.near)
            var waiting: (CGImage, Double)? = (first,pauses[0])
            var seen = pauses[0]
            for index in pauses.indices.dropFirst() {
                try Task.checkCancellation()
                // One that comes before the last was seen long enough is left out.
                if let shown = waiting, shown.1 < step.least - 0.001 { waiting = (shown.0,shown.1 + pauses[index]) }
                else {
                    if let shown = waiting { try autoreleasepool { try made.add(shown.0,shown.1) } }
                    // As soon as it is clear that it doesn’t fit.
                    if made.bytes > most { waiting = nil; break }
                    // Of a file that breaks off, what is there.
                    guard let next = autoreleasepool(invoking:{ picture(index,step.side) }) else { waiting = nil; break }
                    waiting = (next,pauses[index])
                }
                seen += pauses[index]
            }
            if let shown = waiting { try made.add(shown.0,shown.1) }
            if made.bytes <= most { return made.done(made.bytes) }
            if last { return made.done(most) }
            // How large it would be as a whole, and the first step at which that fits. One further at least.
            let whole = Double(made.bytes) * length / max(seen,0.001)
            at = (at + 1..<Self.steps.count).first {
                whole * Self.steps[$0].weight(longest,usual) / step.weight(longest,usual) <= Double(most) * 0.95
            } ?? Self.steps.count - 1
        }
    }

    private func picture(_ index: Int, _ side: Int) -> CGImage? {
        CGImageSourceCreateThumbnailAtIndex(source,index,[kCGImageSourceCreateThumbnailFromImageAlways:true,
            kCGImageSourceCreateThumbnailWithTransform:true,kCGImageSourceThumbnailMaxPixelSize:side] as CFDictionary)
    }
}

/// Writes a moving GIF picture by picture. The system makes the colors of each, and only what changed is drawn again.
private final class GIFWriter {
    private let width: Int
    private let height: Int
    private let near: Int
    /// What is seen now, as red, green, blue and how solid.
    private var shown: [UInt8]
    private var now: [UInt8]
    private var parts = [Data]()
    /// Hundredths that rounding left over.
    private var rest = 0.0
    private var begun = false
    /// Where one spot turns clear again, each picture has to begin on an empty ground.
    private var clears = false
    private(set) var bytes = 0

    init(width: Int, height: Int, near: Int) {
        self.width = width
        self.height = height
        self.near = near
        shown = [UInt8](repeating:0,count:width * height * 4)
        now = shown
        bytes = 13 + 19 + 1
    }

    func add(_ picture: CGImage, _ pause: Double) throws {
        let rect = CGRect(x:0,y:0,width:width,height:height)
        let drawn = now.withUnsafeMutableBytes { bytes -> Bool in
            guard let context = Self.context(bytes.baseAddress,width,height) else { return false }
            context.draw(picture,in:rect)
            return true
        }
        guard drawn else { throw SmallerMovie.Failure.unfit }
        // GIF knows only clear and solid.
        var (left, right, top, bottom) = (width,-1,height,-1)
        let first = !begun, near = self.near
        var turns = false
        now.withUnsafeMutableBufferPointer { now in shown.withUnsafeBufferPointer { shown in
            for y in 0..<height { for x in 0..<width {
                let at = (y * width + x) * 4
                let solid = Int(now[at + 3])
                if solid < 128 {
                    now[at] = 0; now[at + 1] = 0; now[at + 2] = 0; now[at + 3] = 0
                    if shown[at + 3] != 0 { turns = true }
                    continue
                }
                if solid < 255 {
                    for color in 0..<3 { now[at + color] = UInt8(min(255,Int(now[at + color]) * 255 / solid)) }
                    now[at + 3] = 255
                }
            } }
            if turns { return }
            for y in 0..<height { for x in 0..<width {
                let at = (y * width + x) * 4
                guard now[at + 3] != 0 else { continue }
                if shown[at + 3] != 0, abs(Int(now[at]) - Int(shown[at])) <= near, abs(Int(now[at + 1]) - Int(shown[at + 1])) <= near,
                   abs(Int(now[at + 2]) - Int(shown[at + 2])) <= near { continue }
                left = min(left,x); right = max(right,x); top = min(top,y); bottom = max(bottom,y)
            } }
        } }
        if turns && !clears {
            clears = true
            // The one before has to go away as a whole, which it says itself.
            if !parts.isEmpty { try whole() }
        }
        let hundredths = pause * 100 + rest
        var time = max(2,Int(hundredths.rounded()))
        rest = hundredths - Double(time)
        time = min(time,65_535)
        if clears || first {
            if clears, !turns, right < 0, !parts.isEmpty { longer(time); return }
            shown = now
            try write(0,0,width,height,time,all:true)
        } else {
            guard right >= 0 else { longer(time); return }
            try write(left,top,right - left + 1,bottom - top + 1,time,all:false)
        }
        begun = true
    }

    /// Nothing changed: the one before is seen longer.
    private func longer(_ time: Int) {
        guard var last = parts.popLast() else { return }
        let sum = min(65_535,Int(last[4]) + Int(last[5]) << 8 + time)
        last[4] = UInt8(sum & 0xff)
        last[5] = UInt8(sum >> 8)
        parts.append(last)
    }

    private func whole() throws {
        guard var last = parts.popLast() else { return }
        // What is seen now, whole and to be cleared afterwards, in the place of the last one.
        let time = Int(last[4]) + Int(last[5]) << 8
        bytes -= last.count
        last = try part(shown,0,0,width,height,time)
        bytes += last.count
        parts.append(last)
    }

    private func write(_ x: Int, _ y: Int, _ wide: Int, _ high: Int, _ time: Int, all: Bool) throws {
        var piece = [UInt8](repeating:0,count:wide * high * 4)
        for row in 0..<high { for column in 0..<wide {
            let from = ((y + row) * width + x + column) * 4, to = (row * wide + column) * 4
            guard now[from + 3] != 0 else { continue }
            if !all, shown[from + 3] != 0, abs(Int(now[from]) - Int(shown[from])) <= near, abs(Int(now[from + 1]) - Int(shown[from + 1])) <= near,
               abs(Int(now[from + 2]) - Int(shown[from + 2])) <= near { continue }
            for color in 0..<4 { piece[to + color] = now[from + color]; shown[from + color] = now[from + color] }
        } }
        let made = try part(piece,x,y,wide,high,time)
        bytes += made.count
        parts.append(made)
    }

    /// One picture: how it is shown, where, its colors and its content.
    private func part(_ pixels: [UInt8], _ x: Int, _ y: Int, _ wide: Int, _ high: Int, _ time: Int) throws -> Data {
        var pixels = pixels
        let picture = pixels.withUnsafeMutableBytes { Self.context($0.baseAddress,wide,high)?.makeImage() }
        let file = NSMutableData()
        guard let picture, let target = CGImageDestinationCreateWithData(file,"com.compuserve.gif" as CFString,1,nil) else { throw SmallerMovie.Failure.unfit }
        CGImageDestinationAddImage(target,picture,nil)
        guard CGImageDestinationFinalize(target) else { throw SmallerMovie.Failure.unfit }
        let from = [UInt8](file as Data)
        func colors(_ flags: UInt8) -> Int { flags & 0x80 == 0 ? 0 : 3 << (Int(flags & 7) + 1) }
        guard from.count > 13 else { throw SmallerMovie.Failure.unfit }
        var at = 13 + colors(from[10])
        var used = (13..<at), size = from[10] & 7
        var clear: UInt8?
        while at + 10 < from.count {
            if from[at] == 0x21 {
                if from[at + 1] == 0xf9, from[at + 3] & 1 != 0 { clear = from[at + 6] }
                at += 2
                while at < from.count, from[at] != 0 { at += Int(from[at]) + 1 }
                at += 1
            } else if from[at] == 0x2c {
                let flags = from[at + 9], own = colors(flags)
                if own > 0 { used = (at + 10)..<(at + 10 + own); size = flags & 7 }
                let content = at + 10 + own
                var end = content + 1
                while end < from.count, from[end] != 0 { end += Int(from[end]) + 1 }
                guard end < from.count, !used.isEmpty else { break }
                var made = Data([0x21,0xf9,4,(clears ? 2 : 1) << 2 | (clear == nil ? 0 : 1),UInt8(time & 0xff),UInt8(time >> 8),clear ?? 0,0,0x2c])
                for value in [x,y,wide,high] { made.append(UInt8(value & 0xff)); made.append(UInt8(value >> 8)) }
                made.append(0x80 | (flags & 0x40) | size)
                made.append(contentsOf:from[used])
                made.append(contentsOf:from[content...end])
                return made
            } else { break }
        }
        throw SmallerMovie.Failure.unfit
    }

    /// As much of it as fits, for ever again from the start.
    func done(_ most: Int) -> Data {
        var file = Data("GIF89a".utf8)
        for value in [width,height] { file.append(UInt8(value & 0xff)); file.append(UInt8(value >> 8)) }
        file.append(contentsOf:[0x70,0,0,0x21,0xff,11])
        file.append(contentsOf:"NETSCAPE2.0".utf8)
        file.append(contentsOf:[3,1,0,0,0])
        for part in parts {
            guard file.count + part.count < most else { break }
            file.append(part)
        }
        file.append(0x3b)
        return file
    }

    private static func context(_ bytes: UnsafeMutableRawPointer?, _ width: Int, _ height: Int) -> CGContext? {
        let context = CGContext(data:bytes,width:width,height:height,bitsPerComponent:8,bytesPerRow:width * 4,space:CGColorSpace(name:CGColorSpace.sRGB)!,
                                bitmapInfo:CGImageAlphaInfo.premultipliedLast.rawValue)
        context?.setBlendMode(.copy)
        return context
    }
}
