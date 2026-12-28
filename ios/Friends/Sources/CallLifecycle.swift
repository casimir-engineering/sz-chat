import Foundation

/// Count successfully converted buffers, including silence. No level
/// detection or microphone data is retained by the health check.
final class CallInputMonitor {
    private let lock = NSLock()
    private var lastSample = ProcessInfo.processInfo.systemUptime
    private var brought = 0, used = 0

    /// The call’s sound runs from now on.
    func begins(at now: TimeInterval = ProcessInfo.processInfo.systemUptime) {
        lock.withLock { lastSample = max(lastSample,now) }
    }

    /// iOS brought something from the microphone, whether or not it could be used.
    func heard() { lock.withLock { brought += 1 } }

    func sample(at now: TimeInterval = ProcessInfo.processInfo.systemUptime) {
        lock.withLock { lastSample = now; used += 1 }
    }

    var counts: (brought: Int, used: Int) { lock.withLock { (brought,used) } }

    func stalled(at now: TimeInterval) -> Bool {
        lock.withLock { now - lastSample > 2.5 }
    }
}

/// Bind a CallKit UUID to the verified invite, not to a conversation that
/// can carry another call later. Also covers conference handoffs.
struct CallBinding {
    private(set) var uuid: UUID?
    private var invite: CallState?

    mutating func register(_ call: CallState, as value: UUID = UUID()) -> UUID? {
        guard uuid == nil, call.state != .idle, call.state != .incoming || call.allowed else { return nil }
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
