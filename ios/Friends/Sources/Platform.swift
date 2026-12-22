// Native equivalents of the small subset of the Tauri API used by the Friends phone plugin.
import Foundation
import UIKit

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
