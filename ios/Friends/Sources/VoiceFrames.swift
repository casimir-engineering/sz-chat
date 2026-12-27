import Foundation

struct CallState: Equatable {
    enum State: String { case idle, incoming, outgoing, active }
    let state: State
    let id: String
    let conversation: String
    let name: String
    let connecting: Bool
    let route: String
    let transport: String
    let bitrate: Int
    let group: String
    let host: Bool
    let hostName: String
    let participants: Int
    let conferenceMedia: Bool
    let continuing: Bool
    let reconnecting: Bool
    /// Nothing comes through between two people just now. The call goes on by itself, or ends after a while.
    let interrupted: Bool
    let continuityReady: Bool?
    var needsContinuityHint: Bool {
        state == .active && conferenceMedia && participants >= 3 && transport == "Mixed"
            && !reconnecting && continuityReady == false
    }
    var conference: Bool { !group.isEmpty }
    /// What the person sees as "Reconnecting…".
    var lost: Bool { reconnecting || interrupted }
    var canPublish: Bool { !conference || host || conferenceMedia }
    var canReceive: Bool { !host || conferenceMedia }
    /// The library decides which connections can carry a call. A name for one that is new here never ends it.
    var allowed: Bool {
        guard state != .idle else { return false }
        if host || route == "mixed" || transport == "Mixed" {
            return conference && (host || continuing) && route == "mixed" && transport == "Mixed"
        }
        return true
    }
    func canFollow(_ previous: CallState) -> Bool {
        guard state != .idle else { return true }
        if reconnecting && !continuing { return false }
        if continuing && (!conferenceMedia || host || state != .active || previous.state != .active) { return false }
        guard previous.state != .idle else { return true }
        return id == previous.id && conversation == previous.conversation && group == previous.group
            && host == previous.host && conferenceMedia == previous.conferenceMedia
            && (!previous.continuing || continuing)
            && (state == previous.state || state == .active)
    }

    var interval: TimeInterval {
        switch state {
        case .idle: return 0.8
        case .incoming, .outgoing: return 0.25
        case .active: return 0.02
        }
    }

    init(_ value: JSON = [:]) {
        id = value.text("call_id")
        conversation = value.text("conversation_id")
        group = value.text("group_id")
        host = value.flag("host")
        conferenceMedia = value.flag("conference") && value.flag("conference_media")
        continuing = value.flag("conference") && value.flag("continuing")
        reconnecting = value.flag("conference") && value.flag("reconnecting")
        interrupted = !value.flag("conference") && value.flag("interrupted")
        continuityReady = value["continuity_ready"] as? Bool
        hostName = value.text("host_name")
        participants = max(1,value["participants"] as? Int ?? 1)
        name = value.text("name")
        connecting = value.flag("connecting")
        route = value.text("route")
        let method = value.text("transport")
        switch method {
        case "bluetooth": transport = "Bluetooth"
        case "mixed": transport = "Mixed"
        case "udp","tcp","ice": transport = method.uppercased()
        default: transport = route == "bluetooth" ? "Bluetooth" : ""
        }
        bitrate = value["bitrate"] as? Int ?? 0
        let binding = value.flag("conference")
            ? group == conversation && group.utf8.count == 32 && group.allSatisfy { "0123456789abcdef".contains($0) }
            : group.isEmpty && !host
        let valid = binding && (!value.flag("conference_media") || conferenceMedia)
        state = id.isEmpty || conversation.isEmpty || !valid ? .idle : State(rawValue:value.text("state")) ?? .idle
    }
}

/// Exactly 20 ms of 48 kHz mono signed PCM16, little endian on ARM64.
/// Drop stale audio when the direct link can't keep up. No microphone history is kept when muted.
final class VoiceFrames {
    static let samples = 960
    static let bytes = samples * MemoryLayout<Int16>.size
    private let lock = NSLock()
    private var buffer = Data()
    private var muted = false

    func mute(_ value: Bool) {
        lock.lock()
        defer { lock.unlock() }
        muted = value
        buffer.removeAll()
    }

    func append(_ bytes: Data) {
        lock.lock()
        defer { lock.unlock() }
        guard !muted, bytes.count % 2 == 0 else { return }
        buffer.append(bytes)
        if buffer.count > Self.bytes * 6 { buffer.removeFirst(buffer.count - Self.bytes * 6) }
    }

    func take() -> String? {
        lock.lock()
        defer { lock.unlock() }
        guard !muted, buffer.count >= Self.bytes else { return nil }
        defer { buffer.removeFirst(Self.bytes) }
        return buffer.prefix(Self.bytes).base64EncodedString()
    }

    static func decode(_ string: String) -> Data? {
        guard string.utf8.count == (bytes + 2) / 3 * 4,
              let data = Data(base64Encoded:string), data.count == bytes else { return nil }
        return data
    }
}
