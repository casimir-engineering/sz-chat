// No camera, screen, audio device or network access. Exercise VideoToolbox
// in both directions, with a single sender across each radio rate change.
import Foundation
import CoreVideo
typealias JSON = [String:Any]
extension Dictionary where Key == String, Value == Any {
    func text(_ key:String) -> String { self[key] as? String ?? "" }
}
@main enum RadioVideo {
    static func pixels(screen:Bool, phase:Int=0, noisy: Bool=false) -> CVPixelBuffer {
        var image: CVPixelBuffer?
        let width = 1280, height = 720
        let options = [kCVPixelBufferIOSurfacePropertiesKey as String:[:] as [String:Any]] as CFDictionary
        precondition(CVPixelBufferCreate(nil,width,height,kCVPixelFormatType_32BGRA,options,&image)==0)
        let out = image!
        CVPixelBufferLockBaseAddress(out,[])
        defer { CVPixelBufferUnlockBaseAddress(out,[]) }
        let pitch = CVPixelBufferGetBytesPerRow(out)
        var rng:UInt32 = 0x8f24d455
        for y in 0..<height {
            let row = CVPixelBufferGetBaseAddress(out)!.advanced(by:y*pitch).assumingMemoryBound(to:UInt32.self)
            for x in 0..<width {
                rng = rng &* 1664525 &+ 1013904223
                let noise = Int(rng >> 24)
                let dx = x - width / 2 - 15 * phase
                let dy = y - height / 2
                let disk = dx*dx + dy*dy < 180*180
                let tone = (x/8 + y/12) % 128
                var value = disk ? 170 + tone / 3 : 40 + tone + (noise-128)/4
                if screen {
                    let bar = (x / 32 + y / 48) % 7 < 5
                    let stroke = x % 24 < 4 || y % 36 < 6 || x % 24 > 19
                    value = y % 36 < 26 && bar && stroke ? 25 : 227
                    if abs(dx) < 9 { value = 120 }
                }
                if noisy { value = noise }
                row[x] = 0xff000000 | UInt32(value) * 0x010101
            }
        }
        return out
    }
    private static let tiers = [(12,2240), (24,3360), (48,5040), (96,7840), (160,11200), (256,15680)]

    static func stream(_ codec: VideoFormat, screen: Bool, noisy: Bool = false, ip: String? = nil) {
        let sender = VideoSender()
        let decoder = VideoDecoder()
        sender.select(codec)
        defer { sender.stop() }
        sender.failure = { _ in fatalError("Unexpected codec rejection") }
        let face = CGRect(x:0.4,y:0.27,width:0.2,height:0.42)
        func next(_ image: CVPixelBuffer, limit: Int) -> VideoPacket {
            let end = ProcessInfo.processInfo.systemUptime + 4
            while ProcessInfo.processInfo.systemUptime < end {
                sender.queue.sync {
                    if !screen && !noisy { sender.observe([face]) }
                    sender.encode(image,screen:screen)
                }
                RunLoop.main.run(until:Date().addingTimeInterval(0.02))
                if let packet = sender.take() {
                    precondition(packet.bytes.count <= limit && packet.codec == codec)
                    precondition(min(packet.width,packet.height) >= 96, "Below Android hardware decoder minimum")
                    guard let decoded = decoder.decode(packet) else { fatalError("Undecodable low-rate frame") }
                    precondition(decoded.width == packet.width && decoded.height == packet.height)
                    return packet
                }
            }
            fatalError("No low-rate packet from \(codec)")
        }
        let source = pixels(screen:screen,noisy:noisy)
        let moving = pixels(screen:screen,phase:1,noisy:noisy)
        if let ip {
            func setRate(_ rate: Int, probe: Bool = false, paused: Bool = false) -> VideoBudget {
                let budget = VideoBudget(["transport":ip,"video_kbps":rate,"video_probing":probe,"video_paused":paused])
                precondition(!budget.radio && budget.udp == (ip == "udp"))
                sender.feedback(budget)
                return budget
            }
            _ = setRate(96,paused:true)
            sender.queue.sync { sender.encode(source,screen:screen) }
            precondition(sender.take() == nil)
            for (rate,cap) in [(32,2200),(48,3300)] {
                let budget = rate == 32 ? setRate(480,probe:true) : setRate(48)
                precondition(budget.rate == rate && budget.frameBytes == cap && budget.paced)
                let first = next(source,limit:cap)
                let before = ProcessInfo.processInfo.systemUptime
                _ = setRate(rate)
                let following = next(moving,limit:cap)
                let elapsed = ProcessInfo.processInfo.systemUptime - before
                precondition(elapsed + 0.05 >= Double(first.bytes.count * 8) / Double(rate * 750))
                if rate == 32 {
                    precondition(first.key && !following.key, "Successful IP probe lost its reference")
                }
                print(codec, ip, screen ? "screen" : "camera", rate, first.width, first.height,
                      first.bytes.count, following.bytes.count)
            }
            let normal = setRate(480)
            precondition(!normal.paced)
            let recovered = next(source,limit:normal.frameBytes)
            precondition(recovered.key && recovered.width > 320)
            return
        }
        for (rate,cap) in tiers {
            var feedback: JSON = ["route":"bluetooth","transport":"stream","video_kbps":rate,
                                  "video_frame_bytes":cap, "video_probing":rate == 12]
            let budget = VideoBudget(feedback)
            precondition(budget.rate == rate && budget.frameBytes == cap && budget.radio && !budget.udp)
            sender.feedback(budget)
            let constrained = rate == 24 && !screen
            let limit = constrained ? 1792 : cap
            let packet = next(source,limit:limit)
            if rate == 12 {
                precondition(packet.key)
                if !screen { precondition(packet.width == 192 && packet.height == 108) }
            }
            if noisy {
                print(codec, screen ? "screen" : "camera", "noise probe", packet.bytes.count)
                break
            }
            feedback["video_probing"] = false
            sender.feedback(VideoBudget(feedback))
            let before = ProcessInfo.processInfo.systemUptime
            let delta = next(moving,limit:limit)
            let elapsed = ProcessInfo.processInfo.systemUptime - before
            precondition(elapsed + 0.05 >= Double(packet.bytes.count * 8) / Double((constrained ? 16 : rate) * 1000))
            print(codec, screen ? "screen" : "camera", rate, packet.width, packet.height,
                  packet.key ? "key" : "delta", packet.bytes.count, delta.key ? "key" : "delta", delta.bytes.count)
            // Multiple tiers use the same encoder. A periodic key after
            // a delta is expected if the session spans a refresh deadline.
            precondition(!(packet.key && delta.key), "Repeated keyframes after steady budget")
            if constrained {
                precondition(packet.height == 240 && delta.height == 240)
                for phase in 2...6 {
                    let motion = next(pixels(screen:false,phase:phase),limit:limit)
                    precondition(motion.height == 240 && !motion.key)
                }
            }
        }
        if noisy { return }
        sender.feedback(VideoBudget(["route":"bluetooth", "video_kbps":12, "video_paused":true]))
        sender.queue.sync { sender.encode(source,screen:screen) }
        precondition(sender.take() == nil)
        sender.feedback(VideoBudget(["route":"bluetooth", "video_kbps":12, "video_probing":true]))
        precondition(next(source,limit:2240).key, "Resume needs a fresh, budgeted reference")
    }

    static func main() {
        let probe = VideoBudget(["transport":"bluetooth", "video_kbps":256, "video_probing":true])
        precondition(probe.frameBytes == 2240 && probe.rate == 12)
        let mixed = VideoBudget(["transport":"mixed", "video_kbps":24, "video_frame_bytes":3300])
        precondition(mixed.radio && mixed.frameBytes == 3300 && mixed.rate == 24)
        let tcp = VideoBudget(["transport":"stream", "video_kbps":480, "video_probing":true])
        precondition(!tcp.radio && tcp.rate == 32 && tcp.frameBytes == 2200)
        for codec in [VideoFormat.avc, .hevc] {
            for screen in [false,true] {
                for ip in ["udp","stream"] { stream(codec,screen:screen,ip:ip) }
                stream(codec,screen:screen)
                stream(codec,screen:screen,noisy:true)
            }
        }
    }
}
