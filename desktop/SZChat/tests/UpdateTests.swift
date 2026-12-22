import Foundation
import CryptoKit

@main
struct UpdateTests {
    static func refused(_ operation: () throws -> Void) {
        do {
            try operation()
            fatalError("Accepted invalid update")
        } catch {}
    }

    @MainActor static func main() async throws {
        let root = URL(fileURLWithPath: CommandLine.arguments[1]).resolvingSymlinksInPath()
        let app = root.appendingPathComponent("installed/SZ Chat.app")
        let cache = root.appendingPathComponent("cache")
        let base = URL(string: CommandLine.arguments[2])!
        precondition(base.host == "127.0.0.1")
        let key = try Data(contentsOf: root.appendingPathComponent("public.der"))
        let feed = MacUpdateFeed(base: base, key: key)
        let prod = MacUpdateFeed.production
        let file = "SZChat-macos-arm64.json"
        let tagged = "github.com/casimir-engineering/sz-chat/releases/download/26.12.10-1/" + file
        for good in ["https://" + tagged, "https://release-assets.githubusercontent.com/file?a=b",
                     "https://objects.githubusercontent.com/file"] {
            precondition(prod.permitted(URL(string: good)!, filename: file))
        }
        for bad in ["http://" + tagged, "https://user@" + tagged,
                    "https://release-assets.githubusercontent.com:8080/file",
                    "https://github.com/other/sz-chat/releases/download/tag/" + file,
                    "https://github.com.attacker.invalid/casimir-engineering/sz-chat/releases/download/tag/" + file,
                    "https://objects.githubusercontent.com.attacker.invalid/file",
                    "https://" + tagged + "/../other", "https://" + tagged + ".zip"] {
            precondition(!prod.permitted(URL(string: bad)!, filename: file))
        }
        let manifest = try Data(contentsOf: root.appendingPathComponent("feed/release-32/SZChat-macos-arm64.json"))
        let release = try MacRelease.verify(manifest, key: key)
        refused { _ = try MacRelease.verify(manifest, key: MacUpdateFeed.production.key) }
        refused { _ = try MacRelease.verify(manifest + Data(count: 16384), key: key) }
        var envelope = try JSONSerialization.jsonObject(with: manifest) as! [String: String]
        envelope["payload"] = Data("{}".utf8).base64EncodedString()
        refused { _ = try MacRelease.verify(JSONSerialization.data(withJSONObject: envelope), key: key) }
        let now = Date()
        precondition(MacUpdate.due(nil, now: now))
        precondition(MacUpdate.due(now.addingTimeInterval(-86400), now: now))
        precondition(!MacUpdate.due(now.addingTimeInterval(-86399), now: now))
        precondition(MacUpdate.due(now.addingTimeInterval(10), now: now))
        let suite = "app.shenzhen.updatetest." + UUID().uuidString
        let settings = UserDefaults(suiteName: suite)!
        defer { settings.removePersistentDomain(forName: suite) }
        settings.set(now, forKey: "update.lastSuccess")
        let client = MacUpdate(feed: feed, app: app, settings: settings, cache: cache)
        var events: [String] = []
        client.changed = { state, value, _ in
            events.append(state)
            print(state, value)
        }
        func wait(_ state: String) async throws {
            for _ in 0..<400 {
                if events.last == state { return }
                try await Task.sleep(for: .milliseconds(50))
            }
            fatalError("Failed to reach \(state) after \(events)")
        }
        client.start()
        client.push(31)
        client.tick()
        precondition(events == ["current"])
        client.push(32)
        client.push(32)
        try await wait("failed")
        let part = cache.appendingPathComponent(release.sha256 + ".part")
        let size = try part.resourceValues(forKeys: [.fileSizeKey]).fileSize
        precondition(size == 4194304)
        client.check()
        try await wait("ready")
        let fixtures = root.appendingPathComponent("partial")
        try FileManager.default.createDirectory(at: fixtures, withIntermediateDirectories: true)
        let archive = fixtures.appendingPathComponent(release.sha256 + ".part")
        let changed = MacUpdateFeed(base: URL(string: "/changed-tag/", relativeTo: base)!.absoluteURL, key: key)
        do {
            _ = try await changed.latest()
            fatalError("Followed a manifest redirect to a different release")
        } catch UpdateFailure.invalid {}
        let wrong = URL(string: "/casimir-engineering/sz-chat/releases/download/redirect/SZChat-macos-arm64.zip",
                        relativeTo: base)!.absoluteURL
        do {
            _ = try await feed.download(release, from: wrong, to: fixtures) { _ in }
            fatalError("Followed an archive redirect to a different release")
        } catch UpdateFailure.invalid {}
        let (_, source) = try await feed.latest()
        for _ in 0..<2 {
            try Data("test".utf8).write(to: archive)
            _ = try await feed.download(release, from: source, to: fixtures) { _ in }
            try release.checkFile(archive)
        }
        try Data("test".utf8).write(to: archive)
        do {
            _ = try await feed.download(release, from: source, to: fixtures) { _ in }
            fatalError("Retried a rejected download more than once")
        } catch UpdateFailure.invalid {}
        precondition(!FileManager.default.fileExists(atPath: archive.path))
        print("Verified pinned manifest and archive tag, 416 and invalid 206 recovery, bounded retries")
        func local(_ path: String) -> URL { URL(string: path, relativeTo: base)!.absoluteURL }
        let mirrors = [local("/mirror-redirect/"), local("/mirror/")]
        let partial = MacUpdateFeed(base: local("/partial/"), key: key, relays: mirrors)
        let (same, original) = try await partial.latest(minimum: 31)
        precondition(same.sha256 == release.sha256 && original.path.hasPrefix("/partial/"))
        _ = try await partial.download(same, from: original, to: fixtures) { _ in }
        try release.checkFile(archive)
        for path in ["/blocked/", "/portal/"] {
            let fallback = MacUpdateFeed(base: local(path), key: key, relays: mirrors)
            let (offer, url) = try await fallback.latest(minimum: 32)
            precondition(offer.sha256 == release.sha256 && url.path == "/mirror/builds/32/SZChat-macos-arm64.zip")
            try Data("junk".utf8).write(to: archive)
            _ = try await fallback.download(offer, from: url, to: fixtures) { _ in }
            try release.checkFile(archive)
        }
        let untrusted = MacUpdateFeed(base: local("/blocked/"), key: prod.key, relays: mirrors)
        do {
            _ = try await untrusted.latest()
            fatalError("Accepted an unsigned mirror")
        } catch UpdateFailure.invalid {}
        do {
            _ = try await partial.latest(minimum: 33)
            fatalError("Accepted a stale mirror")
        } catch UpdateFailure.invalid {}
        print("Verified blocked GitHub, captive portal, exact mirror paths, cross-source resume, signature and rollback guards")
        let damaged = root.appendingPathComponent("bad.zip")
        try Data("damaged".utf8).write(to: damaged)
        refused { try release.checkFile(damaged) }
        refused { _ = try MacUpdateStage(app: app, current: 32, release: release, archive: part) }
        let rollback = try MacUpdateStage(app: app, current: 31, release: release, archive: part)
        var tried = false
        refused {
            try rollback.install { swapped in
                tried = MacUpdateStage.build(swapped) == 32
                return false
            }
        }
        precondition(tried && MacUpdateStage.build(app) == 31)
        let tampered = try MacUpdateStage(app: app, current: 31, release: release, archive: part)
        try Data("tampered".utf8).write(to: tampered.candidate.appendingPathComponent("Contents/MacOS/szchat-helper"))
        refused { try tampered.install { _ in fatalError("Tampered helper started") } }
        precondition(!client.approve(31) && client.approve(32))
        client.finish()
        precondition(MacUpdateStage.build(app) == 32)
        precondition(!settings.bool(forKey: "update.rollback"))
        print("Verified update hint, daily deadline, manifest, resumed download, helper signature, rollback, install and launch")
    }
}
