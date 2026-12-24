import CoreFoundation
import CryptoKit
import Foundation

/// Wake hints contain no sender, conversation, message text, route, or media.
struct PushEnvelope: Equatable {
    enum Kind: String, Codable { case call, message }

    let kind: Kind
    let target: String
    let event: String
    let issued: Int
    let expires: Int
    let callID: String?
    /// The phone showed “New message” by itself with this push.
    var visible = false

    static func validate(_ payload: [AnyHashable: Any], expected: Kind, target: String,
                         key: Data, now: Int) -> PushEnvelope? {
        // Accept only the silent and the “New message” shapes. NSNumber can bridge
        // a JSON boolean to Int, so apply the same strict check as the version.
        guard key.count == 32, payload.count == 2, let aps = payload["aps"] as? [String: Any] else { return nil }
        let visible = expected == .message && aps["alert"] != nil
        guard visible ? announcement(aps) : (expected == .call && aps.isEmpty) ||
                  (aps.count == 1 && integer(aps["content-available"]) == 1),
              let data = payload["sz_wake"] as? [String: Any],
              let version = integer(data["v"]), version == 1,
              data["kind"] as? String == expected.rawValue,
              let bound = data["target"] as? String, bound == target, uuid(bound),
              let event = data["event"] as? String, uuid(event),
              let issued = integer(data["issued"]), let expires = integer(data["expires"]),
              issued >= now - (visible ? 86_400 : 310), issued <= now + 5, expires > now, expires > issued,
              expires - issued <= (visible ? 86_400 : expected == .call ? 30 : 300),
              let text = data["mac"] as? String, text.utf8.count == 44,
              let mac = Data(base64Encoded: text), mac.count == 32,
              mac.base64EncodedString() == text else { return nil }
        let call = data["call"] as? String
        let fields: Set<String> = ["v", "kind", "target", "event", "issued", "expires", "mac"]
        if expected == .call {
            guard let call, call.utf8.count == 32,
                  call.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }),
                  Set(data.keys) == fields.union(["call"]) else { return nil }
        } else {
            guard Set(data.keys) == fields else { return nil }
        }
        let hint = PushEnvelope(kind: expected, target: bound, event: event, issued: issued, expires: expires,
                                callID: call, visible: visible)
        guard HMAC<SHA256>.isValidAuthenticationCode(mac, authenticating: hint.authenticationData,
                                                      using: SymmetricKey(data: key)) else { return nil }
        return hint
    }

    /// The host names nobody and quotes nothing. Its words are fixed.
    private static func announcement(_ aps: [String: Any]) -> Bool {
        guard let alert = aps["alert"] as? [String: Any], alert.count == 1, alert["body"] as? String == "New message",
              integer(aps["mutable-content"]) == 1, integer(aps["content-available"]) == 1,
              aps["sound"] == nil || aps["sound"] as? String == "default" else { return false }
        return Set(aps.keys).isSubset(of: ["alert", "sound", "mutable-content", "content-available"])
    }

    var authenticationData: Data {
        Data(["szchat-wake-v1", kind.rawValue, target, event, String(issued), String(expires), callID ?? ""]
            .joined(separator: "\n").utf8)
    }

    private static func uuid(_ value: String) -> Bool {
        value.utf8.count == 36 && UUID(uuidString: value)?.uuidString.lowercased() == value
    }

    private static func integer(_ value: Any?) -> Int? {
        guard let number = value as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID(),
              let value = Int(number.stringValue), (0...4_000_000_000).contains(value) else { return nil }
        return value
    }
}

/// Device-local replay guard. Keep expiry for each authenticated event so a
/// process relaunch cannot turn a duplicate notification into a fresh wake.
struct PushReplay: Codable {
    private var events: [String: Int] = [:]

    mutating func record(_ envelope: PushEnvelope, now: Int) -> Bool {
        events = events.filter { $0.value > now }
        guard events[envelope.event] == nil, events.count < 256 else { return false }
        // A “New message” push stays valid for a day. Repeating it only looks for messages once more, so it need not
        // hold a place here that long.
        events[envelope.event] = min(envelope.expires, now + 600)
        return true
    }
}
