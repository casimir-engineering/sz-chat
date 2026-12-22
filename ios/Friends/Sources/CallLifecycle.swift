import Foundation

/// Count successfully converted buffers, including silence. No level
/// detection or microphone data is retained by the health check.
final class CallInputMonitor {
    private let lock = NSLock()
    private var lastSample = ProcessInfo.processInfo.systemUptime

    func sample(at now: TimeInterval = ProcessInfo.processInfo.systemUptime) {
        lock.withLock { lastSample = now }
    }

    func stalled(at now: TimeInterval) -> Bool {
        lock.withLock { now - lastSample > 2.5 }
    }
}

/// Bind a CallKit UUID to the verified invite, not to a conversation that
/// can carry another call later. Also covers conference handoffs.
struct CallBinding {
    private(set) var uuid: UUID?
    private var invite: CallState?

    mutating func register(_ call: CallState) -> UUID? {
        guard uuid == nil, call.state != .idle, call.state != .incoming || call.allowed else { return nil }
        let value = UUID()
        uuid = value
        invite = call
        return value
    }

    func matches(_ value: UUID, _ call: CallState) -> Bool {
        guard value == uuid, let invite, call.state != .idle else { return false }
        return call.id == invite.id && call.conversation == invite.conversation && call.group == invite.group
            && call.host == invite.host && call.conferenceMedia == invite.conferenceMedia
    }
}

/// Background execution is conditional on iOS scheduling the app. Only a
/// live invite or call holds the helper awake across a scene transition.
struct CallPolicy {
    static func poll(ready: Bool, supported: Bool, background: Bool, ring: Bool, hasCall: Bool) -> Bool {
        ready && supported && (!background || ring || hasCall)
    }

    static func capture(active: Bool, allowed: Bool, granted: Bool, managed: Bool,
                        activated: Bool, covered: Bool, interrupted: Bool) -> Bool {
        active && allowed && granted && !interrupted && (managed ? activated : !covered)
    }
}
