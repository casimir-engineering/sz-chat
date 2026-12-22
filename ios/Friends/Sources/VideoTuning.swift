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

struct VideoTuning {
    let screen: Bool
    let kbps: Int
    let fps: Double
    let longest: Int
    private(set) var saturation: Double
    private(set) var backgroundRadius: Double

    mutating func smooth(from last: VideoTuning, elapsed: Double) {
        guard screen == last.screen && kbps < 1600 else { return }
        let mix = exp(-max(0,elapsed) / 0.18)
        saturation += mix * (last.saturation - saturation)
        backgroundRadius += mix * (last.backgroundRadius - backgroundRadius)
        if backgroundRadius < 0.04 { backgroundRadius = 0 }
    }

    init(screen: Bool, kbps: Int, datagram: Bool) {
        self.screen = screen
        let budget = min(datagram ? 3200 : 480,max(96,kbps))
        self.kbps = budget
        let tier = [96,160,256,360,480,720,1000,1600,2400,3200].lastIndex(where:{ $0 <= budget }) ?? 0
        let edge: Int
        if screen {
            fps = [2,3,5,6,8,15,15,15,18,24][tier]
            edge = [960,1280,1280,1280,1440,1920,1920,1920,1920,1920][tier]
        } else {
            fps = [6,8,10,12,15,24,24,24,24,30][tier]
            edge = [320,960,960,960,1080,1280,1280,1280,1600,1920][tier]
        }
        longest = datagram ? edge : min(edge,768)
        saturation = [0.16,0.33,0.56,0.69,0.78,0.86,0.95,1,1,1][tier]
        backgroundRadius = [2.5,2.2,1.8,1.5,1.25,0.9,0,0,0,0][tier]
    }
}
