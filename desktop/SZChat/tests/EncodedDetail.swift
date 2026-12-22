// The same texture appears three times. The first two patches are covered by
// synthetic face bounds, the third is background. The screen case adds 1- and
// 2-pixel strokes. Metrics are from the actual decompressed luma image.
import CoreGraphics
import CoreVideo
import Foundation

typealias JSON = [String: Any]
extension Dictionary where Key == String, Value == Any {
    func text(_ key: String) -> String { self[key] as? String ?? "" }
}

@main
enum DetailProbe {
    static let width = 576, height = 320
    static let centers = [96,288,480]
    static let faces = centers.prefix(2).map { center in
        FacePriority(bounds:CGRect(x:Double(center - 54)/Double(width),y:0.25,
                                   width:108.0/Double(width),height:0.5),strength:1.0)
    }
    static func chart(_ screen: Bool) -> CVPixelBuffer {
        var image: CVPixelBuffer?
        let options = [kCVPixelBufferIOSurfacePropertiesKey as String:[:] as [String:Any]] as CFDictionary
        precondition(CVPixelBufferCreate(nil,width,height,kCVPixelFormatType_32BGRA,options,&image)==0)
        let out = image!
        CVPixelBufferLockBaseAddress(out,[])
        defer { CVPixelBufferUnlockBaseAddress(out,[]) }
        let pitch = CVPixelBufferGetBytesPerRow(out)
        for y in 0..<height {
            let row = CVPixelBufferGetBaseAddress(out)!.advanced(by:y*pitch).assumingMemoryBound(to:UInt32.self)
            for x in 0..<width {
                let dx = x % 192 - 96, dy = y - 160
                var value = 145
                if abs(dx) < 56 && abs(dy) < 56 {
                    // Low contrast camera detail, identical in every patch.
                    value = 145 + ((x % 192 + y/3) % 4 < 2 ? 18 : -18)
                    if screen && x < 384 {
                        let stem = x < 192 ? 1 : 2
                        let u = x % 12, v = y % 18
                        let bar = (v >= 2 && v < 16) && (u < stem || (u >= 7 && u < 7 + stem))
                        let middle = u < 8 && v >= 8 && v < 8 + stem
                        value = bar || middle ? 38 : 228
                    }
                }
                row[x] = 0xff000000 | UInt32(value) * 0x010101
            }
        }
        return out
    }

    static func detail(_ image: CGImage, _ x: Int) -> Double {
        var pixels = [UInt8](repeating:0,count:width*height)
        pixels.withUnsafeMutableBytes { pointer in
            let ctx = CGContext(data:pointer.baseAddress,width:width,height:height,bitsPerComponent:8,
                                bytesPerRow:width,space:CGColorSpaceCreateDeviceGray(),
                                bitmapInfo:CGImageAlphaInfo.none.rawValue)!
            ctx.draw(image,in:CGRect(x:0,y:0,width:width,height:height))
        }
        var sum = 0
        for y in 128..<192 {
            for column in (x-32)..<(x+32) {
                let k = y*width+column
                sum += abs(Int(pixels[k])-Int(pixels[k+1]))
            }
        }
        return Double(sum)/4096
    }

    // Exercise the sender's actual byte limit and retry policy. The
    // encoder alone can produce a first key the sender would discard.
    static func radioPacket(_ source: CVPixelBuffer, _ codec: VideoFormat, _ detect: Bool, _ kbps: Int) -> VideoPacket {
        let sender = VideoSender()
        sender.select(codec)
        defer { sender.stop() }
        func next(_ rate: Int) -> VideoPacket {
            sender.feedback(VideoBudget(["route":"bluetooth","video_kbps":rate]))
            let deadline = ProcessInfo.processInfo.systemUptime + 4
            while ProcessInfo.processInfo.systemUptime < deadline {
                sender.queue.sync {
                    sender.observe(detect ? faces.map { $0.bounds } : [])
                    sender.encode(source,screen:false)
                }
                RunLoop.main.run(until:Date().addingTimeInterval(0.02))
                if let packet = sender.take() { return packet }
            }
            fatalError("No Bluetooth camera frame")
        }
        // Let the detection weights settle on the probe frames first.
        _ = next(12)
        _ = next(12)
        return next(kbps)
    }

    static func directPacket(_ source: CVPixelBuffer, _ codec: VideoFormat, _ kbps: Int, _ screen: Bool, _ detect: Bool, _ priority: Bool) -> VideoPacket? {
        let encoder = VideoEncoder(codec:codec)
        defer { encoder.stop() }
        let done = DispatchSemaphore(value:0)
        var packet: VideoPacket?
        precondition(encoder.encode(source,rotation:0,kbps:kbps,requestKey:true,screen:screen,textPriority:priority,
                                    faces:detect ? faces : []) { result in
            packet = result
            done.signal()
        })
        precondition(done.wait(timeout:.now()+5) == .success)
        return packet
    }

    static func measure(_ codec: VideoFormat, _ kbps: Int, _ screen: Bool, _ detect: Bool, priority: Bool = true, radio: Bool = false) -> [Double] {
        let source = chart(screen)
        let packet = radio ? radioPacket(source,codec,detect,kbps) : directPacket(source,codec,kbps,screen,detect,priority)
        guard let frame = packet, let image = VideoDecoder().decode(frame) else {
            fatalError("Could not decode test card")
        }
        if radio {
            precondition(frame.bytes.count <= 1792 && image.height == 240)
        }
        let d = centers.map { detail(image,$0) }
        let scene = screen ? (priority ? "priority on" : "priority off") : detect ? "two faces" : "no faces"
        let metrics = d.map { String(format:"%.2f",$0) }.joined(separator:" ")
        print("\(codec.rawValue) \(scene) \(kbps) kbit/s \(image.width)x\(image.height) \(frame.bytes.count) bytes  \(metrics)")
        return d
    }

    static func main() {
        for codec in [VideoFormat.hevc, .avc] {
            let radioFaces = measure(codec,24,false,true,radio:true)
            let radioNoFaces = measure(codec,24,false,false,radio:true)
            let neutral = measure(codec,2400,false,true)
            let scarce = measure(codec,360,false,true)
            let empty = measure(codec,360,false,false)
            let text = measure(codec,2400,true,false)
            let limited = measure(codec,360,true,false)
            let plain = measure(codec,360,true,false,priority:false)
            let full = measure(codec,2400,true,false,priority:false)
            // Identical encoder settings and synthetic screen, varying only
            // text priority. The third patch contains texture with no text.
            precondition(limited[2] < plain[2] * 0.5)
            precondition(abs(text[2]-full[2]) < 3)
            for i in 0..<2 {
                precondition(radioFaces[i] > 5 && radioFaces[i] > radioFaces[2] * 2)
                precondition(abs(radioNoFaces[i]-radioNoFaces[2]) < 3)
                precondition(neutral[i] > 8 && abs(neutral[i]-neutral[2]) < 3)
                precondition(abs(empty[i]-empty[2]) < 3)
                precondition(scarce[i] > scarce[2] * 1.2)
                precondition(limited[i] > text[i] * 0.7)
                precondition(limited[i] > plain[i] * 0.85)
                precondition(abs(text[i]-full[i]) < 3)
            }
        }
    }
}
