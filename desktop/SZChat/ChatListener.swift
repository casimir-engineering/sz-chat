import Foundation
import Network

@objc(SZListener)
@MainActor public final class ChatListener: NSObject {
    private static var fetches = [String: Task<Void, Never>]()

    @objc public static var offered: Bool {
        if #available(macOS 26, *) { return DeviceListener.offered }
        return false
    }

    /// What is here, what there is, what this app can remove, and whether the connection may cost the person something.
    @objc(languages:) public static func languages(_ done: @escaping ([String], [String], [String], Bool) -> Void) {
        guard #available(macOS 26, *) else { return done([], [], [], false) }
        Task {
            let known = await DeviceListener.shared.languages()
            done(known.installed, known.supported, known.removable, await costly())
        }
    }

    private static func costly() async -> Bool {
        let monitor = NWPathMonitor()
        for await path in monitor { return path.isExpensive }
        return false
    }

    /// An empty language: the one that fits best.
    @objc(write:language:done:)
    public static func write(_ path: String, language: String, done: @escaping (Bool, String, String) -> Void) {
        guard #available(macOS 26, *) else { return done(false, "", "") }
        Task {
            do {
                let heard = try await DeviceListener.shared.write(URL(fileURLWithPath: path), language: language.isEmpty ? nil : language)
                done(true, heard?.text ?? "", heard?.language ?? "")
            } catch { done(false, "", "") }
        }
    }

    @objc(fetch:done:) public static func fetch(_ language: String, done: @escaping (Bool) -> Void) {
        guard #available(macOS 26, *) else { return done(false) }
        fetches[language]?.cancel()
        fetches[language] = Task {
            do {
                try await DeviceListener.shared.fetch(language)
                done(!Task.isCancelled)
            } catch { done(false) }
        }
    }

    @objc(remove:done:) public static func remove(_ language: String, done: @escaping (Bool) -> Void) {
        guard #available(macOS 26, *) else { return done(false) }
        Task { done(await DeviceListener.shared.remove(language)) }
    }

    @objc(stopFetching:) public static func stopFetching(_ language: String) {
        fetches.removeValue(forKey: language)?.cancel()
    }
}
