import Foundation

enum VideoKind: String { case camera, screen, off }

struct VideoSource: Equatable, Identifiable {
    let id: String
    let name: String
    let kind: VideoKind

    var label: String {
        let type = kind == .screen ? "Screen" : "Camera"
        return name.isEmpty ? type : name + " · " + type
    }
}

/// Selecting a feed never grants permission to decode it. IDs are scoped to this call.
struct VideoSelection: Equatable {
    private(set) var choices: [VideoSource] = []
    private(set) var current: VideoSource?
    private(set) var focus = ""
    private(set) var conference = false
    private(set) var multiple = false
    private var continuing = false

    mutating func select(_ id: String) -> Bool {
        guard multiple, id != focus, id.isEmpty || choices.contains(where:{ $0.id == id }) else { return false }
        current = nil
        focus = id
        return true
    }

    func attach(to fields: inout JSON) {
        if multiple { fields["video_focus"] = focus }
    }

    /// Return true whenever the caller must discard the picture and decoder, including in-flight callbacks.
    mutating func update(_ response: JSON, ready: Bool) -> Bool {
        let previous = self
        conference = response["conference"] as? Bool == true
        multiple = conference && response["conference_media"] as? Bool == true
        continuing = conference && response["continuing"] as? Bool == true
        let available = ready && response["reconnecting"] as? Bool != true
        var ids = Set<String>()
        choices = []
        if multiple, available {
            for item in response["video_sources"] as? [JSON] ?? [] {
                let id = item.text("id")
                guard !id.isEmpty, let kind = VideoKind(rawValue:item.text("kind")),
                      kind != .off, ids.insert(id).inserted else { continue }
                choices.append(VideoSource(id:id,name:item.text("name"),kind:kind))
            }
        }
        if !ids.contains(focus) { focus = "" }
        current = nil
        if available, let kind = VideoKind(rawValue:response.text("video_kind")), kind != .off {
            let id = response.text("video_source")
            if multiple {
                if (focus.isEmpty || focus == id), let source = choices.first(where:{ $0.id == id && $0.kind == kind }) {
                    let name = response.text("video_source_name")
                    current = VideoSource(id:id,name:name.isEmpty ? source.name : name,kind:kind)
                }
            } else if id.isEmpty {
                current = VideoSource(id:"",name:conference ? response.text("host_name") : "",kind:kind)
            }
        }
        return previous.current != current || previous.multiple != multiple || previous.conference != conference
            || previous.continuing != continuing || previous.focus != focus
    }
}

enum VideoFormat: String, CaseIterable {
    case av1, hevc, avc

    static func dimensions(_ width: Int, _ height: Int) -> Bool {
        (1...1920).contains(max(width,height)) && (1...1080).contains(min(width,height))
    }
}

struct VideoSupport {
    var send: [VideoFormat] = []
    var receive: [VideoFormat] = []

    func advertise(_ fields: inout JSON) {
        fields["video_ready"] = true
        fields["video_max_bytes"] = VideoPacket.limit
        fields["video_encoders"] = send.map(\.rawValue)
        fields["video_decoders"] = receive.map(\.rawValue)
    }

    mutating func failed(_ codec: VideoFormat, sending: Bool) {
        if sending { send.removeAll { $0 == codec } }
        else { receive.removeAll { $0 == codec } }
    }
}

struct VideoPacket {
    /// What this app takes. How much may be sent is said with every answer; every app takes `always`.
    static let limit = 512 * 1024
    static let always = 128 * 1024
    let bytes: Data
    let rotation: Int

    let codec: VideoFormat
    let width: Int
    let height: Int
    let key: Bool

    init?(_ bytes: Data, rotation: Int, codec: VideoFormat = .avc, width: Int = 0, height: Int = 0,
          key: Bool? = nil) {
        guard !bytes.isEmpty, bytes.count <= Self.limit, [0,90,180,270].contains(rotation) else { return nil }
        guard VideoFormat.dimensions(width,height) || (codec == .avc && width == 0 && height == 0) else { return nil }
        self.codec = codec
        self.width = width
        self.height = height
        if let key { self.key = key }
        else {
            guard let access = AnnexB.unpack(bytes, codec:codec) else { return nil }
            self.key = access.key
        }
        self.bytes = bytes
        self.rotation = rotation
    }

    init?(frame: JSON) {
        let value = frame.text("video")
        guard !value.isEmpty, value.utf8.count <= (Self.limit + 2) / 3 * 4,
              let bytes = Data(base64Encoded:value) else { return nil }
        guard let codec = VideoFormat(rawValue:frame["video_codec"] as? String ?? "avc") else { return nil }
        self.init(bytes, rotation:frame["video_rotation"] as? Int ?? 0, codec:codec,
                  width:frame["video_width"] as? Int ?? 0, height:frame["video_height"] as? Int ?? 0,
                  key:frame["video_key"] as? Bool)
    }

    func attach(to poll: inout JSON, kind: VideoKind) {
        guard kind != .off else { return }
        poll["video"] = bytes.base64EncodedString()
        poll["video_kind"] = kind.rawValue
        poll["video_rotation"] = rotation
        poll["video_codec"] = codec.rawValue
        poll["video_width"] = width
        poll["video_height"] = height
        poll["video_key"] = key
    }
}

/// VideoToolbox uses length-prefixed units. The direct call carries one Annex-B access unit per poll.
enum AnnexB {
    private static let start: [UInt8] = [0,0,0,1]

    static func annexB(_ avcc: Data, parameters: [Data], codec: VideoFormat = .avc) -> Data? {
        guard codec != .av1 else { return nil }
        guard !avcc.isEmpty, avcc.count <= VideoPacket.limit else { return nil }
        var offset = 0
        var nals = Data()
        var idr = false
        while offset + 4 < avcc.count {
            let length = avcc.withUnsafeBytes { Int(UInt32(bigEndian:$0.loadUnaligned(fromByteOffset:offset, as:UInt32.self))) }
            offset += 4
            guard length > 0, length <= avcc.count - offset else { return nil }
            if codec == .hevc {
                if [19,20].contains((avcc[offset] >> 1) & 63) { idr = true }
            } else if avcc[offset] & 31 == 5 { idr = true }
            nals.append(contentsOf:start)
            nals.append(avcc[offset..<offset + length])
            offset += length
        }
        guard offset == avcc.count else { return nil }
        if !idr { return nals }
        let types = parameters.compactMap { data in data.first.map { codec == .avc ? $0 & 31 : ($0 >> 1) & 63 } }
        guard types == (codec == .avc ? [7,8] : [32,33,34]) else { return nil }
        var output = Data()
        for parameter in parameters {
            output.append(contentsOf:start)
            output.append(parameter)
        }
        output.append(nals)
        return output.count <= VideoPacket.limit ? output : nil
    }

    struct AccessUnit {
        let payload: Data
        let video: Data?
        let sequence: Data?
        let picture: Data?
        let key: Bool
    }

    static func unpack(_ packet: Data, codec: VideoFormat = .avc) -> AccessUnit? {
        guard codec != .av1, packet.count <= VideoPacket.limit else { return nil }
        return packet.withUnsafeBytes { raw -> AccessUnit? in
            let data = raw.bindMemory(to:UInt8.self)
            var ranges = [Range<Int>]()
            var previous: Int?
            var cursor = 0
            while cursor + 2 < data.count {
                if data[cursor] == 0 && data[cursor + 1] == 0 && data[cursor + 2] == 1 {
                    let end = cursor > 0 && data[cursor - 1] == 0 ? cursor - 1 : cursor
                    if let previous {
                        guard end > previous, ranges.count < 64 else { return nil }
                        ranges.append(previous..<end)
                    } else if end != 0 { return nil }
                    cursor += 3
                    previous = cursor
                } else { cursor += 1 }
            }
            guard let previous, previous < data.count else { return nil }
            ranges.append(previous..<data.count)
            var vps: Data?, sps: Data?, pps: Data?
            var key = false
            var avcc = Data()
            for range in ranges {
                let header = data[range.lowerBound]
                guard header & 0x80 == 0 else { return nil }
                let bytes = Data(data[range])
                let type = codec == .avc ? header & 31 : (header >> 1) & 63
                guard bytes.count >= (codec == .avc ? 2 : 3) else { return nil }
                if codec == .hevc && type == 32 {
                    guard vps == nil, bytes.count <= 4096 else { return nil }
                    vps = bytes
                } else if type == (codec == .avc ? 7 : 33) {
                    guard sps == nil, bytes.count <= 4096 else { return nil }
                    sps = bytes
                } else if type == (codec == .avc ? 8 : 34) {
                    guard pps == nil, bytes.count <= 4096 else { return nil }
                    pps = bytes
                } else if (codec == .avc ? [6,9,12] : [35,38,39,40]).contains(type) {
                    continue
                } else {
                    let idr = codec == .avc ? type == 5 : type == 19 || type == 20
                    guard idr || (codec == .avc ? type == 1 : type < 10), avcc.isEmpty || key == idr else { return nil }
                    key = idr
                    var length = UInt32(bytes.count).bigEndian
                    withUnsafeBytes(of:&length) { avcc.append(contentsOf:$0) }
                    avcc.append(bytes)
                }
            }
            guard !avcc.isEmpty, key ? (sps != nil && pps != nil && (codec == .avc || vps != nil))
                                    : (sps == nil && pps == nil && vps == nil) else { return nil }
            return AccessUnit(payload:avcc, video:vps, sequence:sps, picture:pps, key:key)
        }
    }
}

/// Low-overhead, sized OBU stream. Derive the av1C atom for live Main 8-bit 4:2:0 SDR.
enum AV1Sequence {
    private struct Bits {
        var bytes: Data
        var index = 0
        mutating func skip(_ count: Int) -> Bool {
            guard count >= 0, index + count <= bytes.count * 8 else { return false }
            index += count
            return true
        }
        mutating func timing() -> Int? {
            guard let present = read(1) else { return nil }
            if present == 0 { return 0 }
            guard skip(64), let equal = read(1) else { return nil }
            if equal == 1 {
                var leading = 0
                while read(1) == 0 {
                    leading += 1
                    if leading > 31 { return nil }
                }
                guard skip(leading) else { return nil }
            }
            guard let model = read(1) else { return nil }
            if model == 0 { return 0 }
            guard let delay = read(5), skip(42) else { return nil }
            return delay + 1
        }

        mutating func read(_ count: Int) -> Int? {
            guard index + count <= bytes.count * 8, (0...32).contains(count) else { return nil }
            var value = 0
            for _ in 0..<count {
                value = (value << 1) | Int((bytes[index / 8] >> (7 - index % 8)) & 1)
                index += 1
            }
            return value
        }
    }

    static func atom(_ frame: Data, width: Int, height: Int) -> Data? {
        guard VideoFormat.dimensions(width,height), frame.count <= VideoPacket.limit else { return nil }
        var offset = 0
        while offset < frame.count {
            let start = offset
            let header = frame[offset]
            guard header & 0x83 == 2 else { return nil }
            offset += header & 4 == 0 ? 1 : 2
            var count = 0
            for shift in stride(from:0, through:21, by:7) {
                guard offset < frame.count else { return nil }
                let byte = frame[offset]
                offset += 1
                count |= Int(byte & 127) << shift
                if byte < 128 { break }
                if shift == 21 { return nil }
            }
            guard count <= frame.count - offset else { return nil }
            if (header >> 3) & 15 == 1 {
                guard count <= 4096 else { return nil }
                var bits = Bits(bytes:Data(frame[offset..<offset+count]))
                // Main profile live sequences, including Android timing and per-point model data.
                guard bits.read(3) == 0, bits.skip(1), bits.read(1) == 0, let model = bits.timing(),
                      let delay = bits.read(1), let points = bits.read(5) else { return nil }
                var level = 0
                var tier = 0
                for index in 0...points {
                    guard bits.read(12) != nil, let pointLevel = bits.read(5) else { return nil }
                    let pointTier = pointLevel > 7 ? bits.read(1) : 0
                    guard let pointTier else { return nil }
                    if index == 0 { level = pointLevel; tier = pointTier }
                    if model > 0 && bits.read(1) == 1 && !bits.skip(model * 2 + 1) { return nil }
                    if delay == 1 && bits.read(1) == 1 && bits.read(4) == nil { return nil }
                }
                guard let w = bits.read(4), let h = bits.read(4),
                      bits.read(w + 1) == width - 1, bits.read(h + 1) == height - 1 else { return nil }
                if bits.read(1) == 1 && !bits.skip(7) { return nil }
                guard bits.skip(7), let order = bits.read(1) else { return nil }
                if order == 1 && !bits.skip(2) { return nil }
                let screen = bits.read(1) == 1 || bits.read(1) == 1
                if screen && bits.read(1) == 0 && !bits.skip(1) { return nil }
                if order == 1 && !bits.skip(3) { return nil }
                guard bits.skip(3), bits.read(1) == 0, bits.read(1) == 0 else { return nil }
                var config = Data([0x81, UInt8(level), UInt8(tier << 7) | 0x0c, 0])
                config.append(frame[start..<offset+count])
                return config
            }
            offset += count
        }
        return nil
    }
}
