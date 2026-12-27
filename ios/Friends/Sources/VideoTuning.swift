import Foundation

/// Short-lived geometry in normalized sensor coordinates, with the origin at top left.
struct FacePriority {
    let bounds: CGRect
    let strength: Double

    static let limit = 6

    /// A crowded frame shares up to six overlapping ellipses rather than dropping extra people.
    static func compact(_ faces: [FacePriority]) -> [FacePriority] {
        guard faces.count > limit else { return faces }
        var tiles = [FacePriority?](repeating:nil,count:limit)
        for face in faces {
            let box = face.bounds
            guard box.midX.isFinite && box.midY.isFinite else { continue }
            let i = Int(min(2,max(0,box.midX * 3))) + (box.midY >= 0.5 ? 3 : 0)
            if let old = tiles[i] {
                tiles[i] = FacePriority(bounds:old.bounds.union(box),strength:max(old.strength,face.strength))
            } else { tiles[i] = face }
        }
        return tiles.compactMap { $0 }
    }
}

struct AutoFraming {
    private struct Region {
        var bounds: CGRect
        var target: CGRect
        var seen: Double
        var strength = 0.0
    }
    private(set) var crop = CGRect(x:0,y:0,width:1,height:1)
    private(set) var faces: [FacePriority] = []
    private var regions: [Region] = []
    private var target = CGRect(x:0,y:0,width:1,height:1)
    private var seen: Double = -.infinity
    private var last: Double?

    mutating func observe(_ boxes: [CGRect], now: Double) {
        let unit = CGRect(x:0,y:0,width:1,height:1)
        var area = CGRect.null
        regions.removeAll { now - $0.seen >= 1.25 }
        var available = Array(regions.indices)
        let valid = boxes.compactMap { box -> FacePriority? in
            guard box.width > 0.025 && box.height > 0.025 && unit.contains(box) else { return nil }
            return FacePriority(bounds:box,strength:1)
        }
        for face in FacePriority.compact(valid) {
            let box = face.bounds
            area = area.union(box)
            // Associate by position only, without assigning or retaining face identifiers.
            func distance(_ index: Int) -> Double {
                let previous = regions[index].target
                return hypot((box.midX - previous.midX) / max(box.width,previous.width),
                             (box.midY - previous.midY) / max(box.height,previous.height))
            }
            let closest = available.min(by:{ distance($0) < distance($1) })
            if let i = closest, distance(i) < 0.95, now - regions[i].seen < 0.8 {
                regions[i].target = box
                regions[i].seen = now
                available.removeAll { $0 == i }
            } else if regions.count < FacePriority.limit {
                regions.append(Region(bounds:box,target:box,seen:now))
            } else if let i = closest {
                regions[i] = Region(bounds:box,target:box,seen:now)
                available.removeAll { $0 == i }
            }
        }
        guard !area.isNull else { return }
        let side = min(1,max(0.76,max(area.width,area.height) * 2.1))
        let next = CGRect(x:min(1-side,max(0,area.midX - side * 0.5)),
                          y:min(1-side,max(0,area.midY - side * 0.42)),
                          width:side,height:side)
        if max(abs(next.midX - target.midX),abs(next.midY - target.midY),abs(next.width-target.width)) > 0.012 {
            target = next
        }
        seen = now
    }

    private func eased(_ from: CGRect, _ to: CGRect, _ k: Double) -> CGRect {
        CGRect(x:from.minX + k * (to.minX - from.minX),y:from.minY + k * (to.minY - from.minY),
               width:from.width + k * (to.width - from.width),height:from.height + k * (to.height - from.height))
    }

    mutating func tick(_ now: Double) -> CGRect {
        let dt = min(0.12,max(0,now - (last ?? now)))
        last = now
        if now - seen > 0.6 { target = CGRect(x:0,y:0,width:1,height:1) }
        crop = eased(crop,target,1 - exp(-dt / 0.34))
        faces.removeAll(keepingCapacity:true)
        regions.removeAll { now - $0.seen >= 1.25 }
        for i in regions.indices {
            var region = regions[i]
            region.bounds = eased(region.bounds,region.target,1 - exp(-dt / 0.085))
            let present = now - region.seen < 0.3
            region.strength += (present ? 1 - region.strength : -region.strength)
                * (1 - exp(-dt / (present ? 0.1 : 0.18)))
            regions[i] = region
            if region.strength > 0.005 {
                faces.append(FacePriority(bounds:region.bounds,strength:region.strength))
            }
        }
        return crop
    }
}

/// The direct Bluetooth link needs to admit the first keyframe before the
/// remote end knows a video source is available. Match the helper's radio
/// ladder even when an older helper omits the per-frame limit.
struct RadioVideoTier {
    let rate: Int
    let bytes: Int
    let cameraFPS: Double
    let cameraEdge: Int
    let screenFPS: Double
    let screenEdge: Int

    private static let tiers = [
        RadioVideoTier(rate:12, bytes:2240, cameraFPS:2, cameraEdge:192, screenFPS:1, screenEdge:256),
        RadioVideoTier(rate:24, bytes:3360, cameraFPS:3, cameraEdge:432, screenFPS:1, screenEdge:320),
        RadioVideoTier(rate:48, bytes:5040, cameraFPS:4, cameraEdge:432, screenFPS:2, screenEdge:448),
        RadioVideoTier(rate:96, bytes:7840, cameraFPS:6, cameraEdge:432, screenFPS:3, screenEdge:576),
        RadioVideoTier(rate:160, bytes:11200, cameraFPS:8, cameraEdge:448, screenFPS:4, screenEdge:672),
        RadioVideoTier(rate:256, bytes:15680, cameraFPS:10, cameraEdge:576, screenFPS:5, screenEdge:768),
    ]

    static func at(_ kbps: Int) -> RadioVideoTier {
        tiers.last(where:{ $0.rate <= kbps }) ?? tiers[0]
    }
}

/// Leave room for encrypted framing and speech. VideoToolbox's average
/// rate alone does not limit the burst from a large reference picture.
struct VideoBurstLimit {
    let payloadKbps: Int
    let bytes: Int

    static func forSource(rate: Int, screen: Bool, radio: Bool) -> VideoBurstLimit? {
        if !radio && rate < 96 {
            return rate < 48 ? VideoBurstLimit(payloadKbps:24,bytes:2200) : VideoBurstLimit(payloadKbps:36,bytes:3300)
        }
        #if os(macOS)
        if radio && !screen && rate == 24 { return VideoBurstLimit(payloadKbps:16,bytes:8 * 224) }
        #endif
        return nil
    }
}

struct VideoTuning {
    let screen: Bool
    let kbps: Int
    let fps: Double
    let longest: Int
    let burstLimit: VideoBurstLimit?
    var encoderKbps: Int { burstLimit?.payloadKbps ?? kbps }
    private(set) var saturation: Double
    private(set) var backgroundRadius: Double

    /// Qualcomm's AVC and HEVC decoders require both axes to be at
    /// least 96 pixels. Keep that floor even after repeated IDR retries.
    /// A very wide window gets padding instead of stretching or cropping.
    func dimensions(width: Int, height: Int, edgeLimit: Int, radio: Bool) -> (content: CGSize, canvas: CGSize) {
        let long = Double(max(width,height))
        let short = Double(min(width,height))
        let target = radio && !screen && (24...96).contains(kbps) ? 240.0 : 1080.0
        let desired = min(1, Double(min(longest,edgeLimit)) / long, target / short)
        let minimum = min(1, 256 / long, max(96 / short, 192 / long))
        let scale = max(desired,minimum)
        let w = max(2, Int(Double(width) * scale) & ~1)
        let h = max(2, Int(Double(height) * scale) & ~1)
        return (CGSize(width:w,height:h), CGSize(width:max(96,w),height:max(96,h)))
    }

    mutating func smooth(from last: VideoTuning, elapsed: Double) {
        guard screen == last.screen && kbps < 1600 else { return }
        let mix = exp(-max(0,elapsed) / 0.18)
        saturation += mix * (last.saturation - saturation)
        backgroundRadius += mix * (last.backgroundRadius - backgroundRadius)
        if backgroundRadius < 0.04 { backgroundRadius = 0 }
    }

    init(screen: Bool, kbps: Int, datagram: Bool, radio: Bool = false) {
        self.screen = screen
        if radio {
            let tier = RadioVideoTier.at(kbps)
            self.kbps = tier.rate
            burstLimit = VideoBurstLimit.forSource(rate:tier.rate,screen:screen,radio:true)
            fps = screen ? tier.screenFPS : (burstLimit != nil ? 2 : tier.cameraFPS)
            longest = screen ? tier.screenEdge : tier.cameraEdge
            saturation = min(0.56, Double(tier.rate) / 480)
            backgroundRadius = screen ? 2.5 - saturation : max(2, 4 - Double(tier.rate) / 96)
            return
        }
        burstLimit = VideoBurstLimit.forSource(rate:kbps,screen:screen,radio:false)
        if burstLimit != nil {
            let probe = kbps < 48
            self.kbps = probe ? 32 : 48
            fps = screen ? 1 : (probe ? 2 : 3)
            longest = screen ? (probe ? 320 : 448) : (probe ? 256 : 320)
            saturation = probe ? 0.06 : 0.10
            backgroundRadius = screen ? 2.5 : (probe ? 3.8 : 3.6)
            return
        }
        let budget = min(8000,max(96,kbps))
        self.kbps = budget
        let tier = [96,160,256,360,480,720,1000,1600,2400,3200,4800].lastIndex(where:{ $0 <= budget }) ?? 0
        let edge: Int
        if screen {
            fps = [2,3,5,6,8,15,15,15,18,24,30][tier]
            edge = [960,1280,1280,1280,1440,1920,1920,1920,1920,1920,1920][tier]
        } else {
            fps = [6,8,10,12,15,24,24,24,24,30,30][tier]
            edge = [320,960,960,960,1080,1280,1280,1280,1600,1920,1920][tier]
        }
        // Other lines carry a smaller picture per message.
        longest = datagram ? edge : min(edge,1280)
        saturation = [0.16,0.33,0.56,0.69,0.78,0.86,0.95,1,1,1,1][tier]
        backgroundRadius = [2.5,2.2,1.8,1.5,1.25,0.9,0,0,0,0,0][tier]
    }
}
