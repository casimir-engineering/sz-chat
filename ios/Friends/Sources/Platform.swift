// Native equivalents of the small subset of the Tauri API used by the Friends phone plugin.
import Foundation
import UIKit

/// Whether the app is in the background, also when a push started it there. Read from any thread.
enum AppPlace {
    private static let lock = NSLock()
    private static var behind = false

    static var background: Bool { lock.withLock { behind } }

    /// Whether this iPhone is charging and how full it is, as far as iOS says it.
    static var power: [String: Any] { lock.withLock { fed } }
    private static var fed: [String: Any] = [:]

    /// Called once, on the main thread, while the app launches.
    static func watch() {
        set(UIApplication.shared.applicationState == .background)
        for (name, value) in [(UIApplication.didEnterBackgroundNotification, true), (UIApplication.willEnterForegroundNotification, false)] {
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { _ in set(value) }
        }
        UIDevice.current.isBatteryMonitoringEnabled = true
        readPower()
        for name in [UIDevice.batteryStateDidChangeNotification, UIDevice.batteryLevelDidChangeNotification] {
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { _ in readPower() }
        }
    }

    private static func set(_ value: Bool) { lock.withLock { behind = value } }

    private static func readPower() {
        let device = UIDevice.current
        var now: [String: Any] = [:]
        if device.batteryState != .unknown { now["charging"] = device.batteryState != .unplugged }
        if device.batteryLevel >= 0 { now["battery"] = Int((device.batteryLevel * 100).rounded()) }
        lock.withLock { fed = now }
    }
}

public class Plugin: NSObject {
    var manager: Plugin { self }
    var viewController: UIViewController? {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        return scenes.first { $0.activationState == .foregroundActive }?.keyWindow?.rootViewController
    }
}

final class Invoke: NSObject {
    let id: UInt64
    let data: Data

    init(id: UInt64, payload: Data) {
        self.id = id
        self.data = payload
    }

    func parseArgs<T: Decodable>(_ type: T.Type) throws -> T {
        try JSONDecoder().decode(type, from: data)
    }

    func resolve(_ result: [String: Any] = [:]) {
        guard JSONSerialization.isValidJSONObject(result),
              let bytes = try? JSONSerialization.data(withJSONObject: result) else {
            return reject("Invalid response")
        }
        String(decoding: bytes, as: UTF8.self).withCString { friends_reply(id, $0) }
    }

    func reject(_ message: String) { friends_reply(id, "null") }
}

struct Channel: Decodable {
    let id: UInt64
    init(from decoder: Decoder) throws {
        id = try decoder.singleValueContainer().decode(UInt64.self)
    }

    func send<T: Encodable>(_ value: T) throws {
        let message = try JSONEncoder().encode(value)
        String(decoding: message, as: UTF8.self).withCString { friends_reply(id, $0) }
    }
}

private let incoming = DispatchQueue(label: "app.shenzhen.messenger.decode", qos: .userInitiated)

@_cdecl("friends_to_swift")
func friendsToSwift(_ text: UnsafePointer<CChar>) {
    let data = Data(bytes: text, count: strlen(text))
    incoming.async {
        guard let frame = try? JSONSerialization.jsonObject(with: data) as? JSON else { return }
        if let command = frame["command"] as? String, let id = frame["id"] as? UInt64,
           let payload = try? JSONSerialization.data(withJSONObject: frame["payload"] ?? [:]) {
            let invoke = Invoke(id: id, payload: payload)
            DispatchQueue.main.async {
                do { try Friends.shared.plugin.dispatch(command, invoke) }
                catch { invoke.reject("Invalid Friends command") }
            }
        } else {
            DispatchQueue.main.async { Friends.shared.receive(frame) }
        }
    }
}
