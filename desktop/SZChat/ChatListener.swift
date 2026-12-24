import Foundation

@objc(SZListener)
@MainActor public final class ChatListener: NSObject {
    private static var fetches = [String: Task<Void, Never>]()

    @objc public static var offered: Bool {
        if #available(macOS 26, *) { return DeviceListener.offered }
        return false
    }

    @objc(languages:) public static func languages(_ done: @escaping ([String], [String]) -> Void) {
        guard #available(macOS 26, *) else { return done([], []) }
        Task {
            let known = await DeviceListener.shared.languages()
            done(known.installed, known.supported)
        }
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

    @objc(stopFetching:) public static func stopFetching(_ language: String) {
        fetches.removeValue(forKey: language)?.cancel()
    }
}
